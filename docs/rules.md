# Write your own rules

This page is about the newest code. If you use a release, read its own docs, such as [the docs of `v0.0.1`](https://github.com/M4TTH3/zeroday/tree/v0.0.1/docs).

First copy the [template](../template) into your repo, as its [README](../template/README.md) says. It is a small Rust program with a list of rules in `src/main.rs`.

## Check what your team decided

For many rules, you only add a `Decision` to the list, with a name and what people should do instead:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Decision, SqlInjection, Syntax};

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        SqlInjection,
        Decision::new("no-database-in-handlers", "call a service instead")
            .no_use("sqlx")
            .no_use("crate::db")
            .in_files("src/handlers"),
        Decision::new("one-place-for-settings", "read settings in src/config")
            .no_call("std::env::var")
            .except_in("src/config"),
        Decision::new("simple-loops", "use a for loop, which has an end")
            .no_recursion()
            .no_syntax(Syntax::Loop)
            .no_syntax(Syntax::While),
    ])
}
```

| What you decided | How to check it |
|---|---|
| A library or module that some code may not use | `no_use("sqlx")`, or `no_use("crate::db")` for your own |
| Which module may use which | `layers`, from top to bottom. None may use one above it. With `strict_layers`, only the one right below |
| No circular dependencies | `no_module_loops("crate")`, which finds modules that need each other |
| No recursion, `while`, `unsafe` and so on | `no_recursion`, `no_syntax` |
| Functions, methods or macros nobody should call | `no_call("println!")` |
| A function everybody has to call | `must_call("check_permission")` |
| A function that needs another one with it | `no_call_without("glob::glob", "escape_pattern")` |
| How things are named, and how long functions are | `type_names("Handler$")`, `function_names`, `max_function_lines` |
| Text that should not be in some files | `no_text("DROP TABLE")` |

`in_files` and `except_in` say which files count. `why` links to the reason, and `with_tests` also checks test code.

**A scan still passes if you mistype a folder, a layer or a name with `crate::`**, or if your settings leave out every file. Look at `problems` in the manifest, which lists these. Nothing notices a typo in the name of a library.

Any other rule can have `in_files` and `except_in` too, after you import `zeroday::rules::Adjust`, as in `Unwrap.in_files("src/handlers")`. To leave out a folder for all rules, use `zeroday::rules::leave_out("src/generated", plugins![..])`. They can still follow data through it. A scan also reads your own rules, so a rule can report something in `zeroday/src`. To avoid that, leave out `"zeroday"`.

For more examples, see [our own decisions](../zeroday/src/main.rs).

## The built in rules

The `zeroday` program has all of these but the last. In your own scanner, add the ones you want to the list, such as `SqlInjection`.

| Rule | Reports |
|---|---|
| `sql-injection` | Text from a web request that becomes part of a SQL command |
| `path-traversal` | A file whose path comes from a web request |
| `command-injection` | Text from a web request in a command that the server runs |
| `request-forgery` | A request that the server sends to an address with text from a web request |
| `open-redirect` | A redirect to an address that a visitor can choose |
| `archive-path` | A file that is written, moved or deleted, and whose path comes out of a zip, tar, 7z, rar or cab file |
| `huge-allocation` | Memory for as many items as a file or message says it has, without a limit |
| `panic-on-input` | Code that panics if data or text is not as expected, such as `data.split_at(length)` with a length out of the data, or `&text[..200]` in the middle of a character |
| `fixed-temp-file` | A file, folder or socket with a name that others can guess, in a folder where every user can write, such as `/tmp/app.pid` |
| `secret-in-log` | A password, token or key in a log or in the text of an error. Also if `{:?}` or `#[instrument]` prints it |
| `incomplete-address-check` | A check that should keep requests out of your own network, but forgets addresses such as `0.0.0.0` or `169.254.169.254` |
| `no-certificate-check` | A TLS or SSH connection that does not check who the server is, unless a setting such as `insecure` asks for it |
| `endless-nesting` | A parser that calls itself for each level of its input with no limit, so a small file can end the program |
| `send-without-bound` | An `unsafe impl<T> Send` or `Sync` that never says what `T` needs, so safe code can use an `Rc` or a `Cell` from two threads |
| `uninitialized-memory` | Memory that nobody wrote to yet, given to a reader or function that the caller picks |
| `unwrap` | Every `unwrap()`. It is only an example of a simple rule, and off unless you add `Unwrap` |

The first five know web frameworks such as axum, actix-web and rocket, GraphQL libraries such as async-graphql, database libraries such as sqlx, diesel and rusqlite, and HTTP clients such as reqwest and ureq.

The four after `fixed-temp-file` go by the names of variables, functions and libraries, so they miss a password that is called `text`. The last two before `unwrap` look at `unsafe` code, and are most useful in a library. The comment above each one in [`crates/zeroday/src/rules`](../crates/zeroday/src/rules) says what else it misses.

## Write a rule in Rust

For anything else, a rule is a small Rust type. This one finds every order that can be deleted although `check_permission` said no, or nobody asked it. The check can also be in a helper:

```rust
use zeroday::sdk::{FileCx, Findings, Plugin};

struct DeleteNeedsPermission;

impl Plugin for DeleteNeedsPermission {
    fn id(&self) -> &'static str {
        "delete-needs-permission"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for delete in cx.calls("crate::db::delete_order") {
            if !delete.is_allowed_by("crate::auth::check_permission") {
                out.report(delete, "check the permission before you delete something");
            }
        }
    }
}
```

A rule can also look at imports, names, types, recursion, who calls a function, and plain text in any file. This shows everything, also for a `Decision`:

```bash
cargo doc --open --manifest-path zeroday/Cargo.toml -p zeroday
```

`outline` shows how a rule sees some code, which can also be a file or a line such as `src/main.rs:12`:

```console
$ cargo zeroday outline 'text[..200]'
Index(Path text, range(200))
```

While you work on a rule, a scan with `--rule` only runs that one. `rules` in the manifest says how many seconds each rule took, so without `--rule` you see which one is slow:

```bash
cargo zeroday scan . --out zeroday-out --rule delete-needs-permission
```

### Ask what the code does

A rule does not have to go by names alone:

| You want to know | Use |
|---|---|
| Which function a call means | `call.is_surely_named("sqlx::query")` and `call.sure_targets()` if that makes the code fine. `call.is_named(..)` and `call.possible_targets()` if it is the problem, because they also have the ones that it only may mean |
| Whether some code only runs if a check said yes | `code.is_allowed_by("crate::auth::check")` |
| Whether some code only runs if a call gave no error | `code.is_after_success_of("crate::db::save")`, or `cx.successes(..)` for more than a name |
| Which calls gave an error each time some code runs | `code.failed_before()`. A `None` is no error, as when a list is empty |
| What always runs before some code | `code.is_always_after(..)` |
| Whether a function always does something that has to go well, itself or through others | `function.always_calls("crate::auth::check")`, or `cx.always(..)` for more than a name. This is for a check, or for an audit log that has to be there. It counts from where somebody looks at the error, so with `let r = check(user); delete(); r?;`, it is too late for the `delete()`. `let _ = check(user);` does not count, and neither does an `async` one without an `.await`. A `bool` that nobody looks at does count, so use `is_allowed_by` for that |
| Whether a function always tries something, such as to clean up with `let _ = remove_file(path);` | `function.always_tries("std::fs::remove_file")`, or `cx.always(..).also_if_it_fails()`. This is for something where you cannot do more if it fails. It also has to be there before each error, as the file stays otherwise |
| Where a variable can change after its `let` | `variable.variable_changes()` |
| Where a function can end without something, such as a `commit` | `begin.exits_without(..)`. For `return x`, `exit.code` is all of it and `exit.value()` is the `x` |
| How a value was compared before some place, such as `!= 0` or `< list.len()` | `count.comparisons()`, without those where something could have changed the value |
| Whether two pieces of code name the same variable or field, also after `let a = &b;` | `a.is_same_variable(b)` |
| Whether a no of a check ends the function, and what still runs after it | `check.if_it_says(false).exits_without(\|code\| code == check)`. If `is_known()` is `false`, zeroday could not follow the answer, and some of the ways may be those after a yes. That is so if it goes into a list, a `Cell`, a branch of `select!`, a macro of yours, or a function that your own function calls, and if it picks another value, such as a role. In a loop, the check can run again and say yes, so stop there |
| Whether a web handler refuses there, as with `StatusCode::NOT_FOUND` | `exit.ends_well()`, or `exit.possible_statuses()` for the number. Both also know the status in a field of your own error, as after `return AppError::not_found("..").into_response();`. For a rule about something that has to end, such as a transaction, `exit.is_error()` is the right one, because a handler can refuse and still leave it open |
| What runs while a lock or a file is still open | `lock.code_while_alive()` |
| What happens to a value in the end, such as a program that nobody waits for: dropped, given to a call, returned or put into a field | `spawn.value_ends()`, or `value_ends_without(..)` for what somebody forgot |
| What can leave a loop or a block: `break`, `return`, `?` and macros such as `bail!` | `one_loop.ways_out()` |
| All code that has a value, as each `job` after `let job = start()?` | `start.value_uses()` |
| Which arms of a `match` can take a variant, and which ones hide a new variant, as `_` does | `one_match.arms_for("crate::Error::Io")`, `one_match.arms_for_others()` |
| Which `if` or `match` decides whether some code runs | `code.conditions()` |
| Who calls a function, and what it can end up calling | `function.possible_callers()`, `function.reaches("sqlx::query")` |
| What a function ends up doing, or everybody who gets to some code | `cx.walk()`, and `cx.walk().at_least(Certainty::Sure)` for only the calls that surely go there |
| What a value is without `&`, `?`, `.unwrap()` or `.clone()`, and what a variable was made from | `code.unwrapped()`, `code.without_casts()`, `code.made_from()` |
| Whether a variable is the `e` in `Err(e)` or `map_err(\|e\| ..)`, and what that error comes from | `code.made_from_error()` |
| Whether two pieces of code are the same value, as `from_secs(60)` and `from_secs(MINUTE)` | `a.is_same_value(b)` |
| What a field gets, also through a constructor such as `Limits::new(x)` | `limits.field_values("delay")` |
| Which texts a query can be, with constants, variables and `format!` | `query.possible_texts()` |
| Whether a number is fine, because it has a maximum or a minimum or is not zero, also after `check(count)?` | `cx.maximums()`, `cx.minimums()` |
| Whether a list has an item with some index, so that `list[i]` does not panic | `fits_in(list)` of each one in `cx.maximums()` whose `uses()` have the index |
| Where a text or a list is not too long | `cx.limited_texts()`, which is for a `Vec` too. It leaves out a short list with long items, such as a `Vec<String>`, and a maximum from your settings, such as `self.max_count()`. For those, take `lists()` of each one in `cx.maximums()`. The `lists()` of each one in `cx.minimums()` are not empty, if it `is_not_zero()` |
| Which type some code has | `code.type_of()`, or `code.has_type("crate::Db")` for one that you know. Some types have a made up name, such as `(list)` for a slice or an array and `(tuple)` for `(A, B)` |
| Whether some code is there on Windows, or with a feature | `code.is_built(..)` |
| The package that some code is in, with its features and dependencies | `code.package()`, or `cx.packages()` for all |
| Whether two pieces of code are ever in one build | `one.is_built_with(other)` |
| Which types have a trait | `cx.impls_of("crate::jobs::Job")`, with `self_type()` for each |
| The method in the trait, for one in an `impl` of your own trait. It often has the docs | `method.in_trait()` |
| What a type, field or function in a macro of your own is in each call of the macro. Its `name()` is only `$name`, and `full_names()` has the names from all calls | `code.macro_versions()` |
| What a type derives, and what its attributes and comments say | `ty.derives("Serialize")`, `ty.has_attribute("deprecated")`, `ty.attribute_args("serde")`, `ty.docs()` |
| Whether somebody wrote a reason above some code, beside it, or in the middle of a chain | `code.comments()`, also from outside of a closure or an `unsafe` block with only this code in it |
| What is in a tuple or an array, such as `(1, x)` | `tuple.parts()` |

If zeroday cannot know something, it does not guess in silence. The docs of each say what you get then, such as `None`, or a `no` from `is_always_after`. The [rules of a small shop](../crates/system-tests/src/shop.rs) use most of these.

## Look at every address of a web server

`endpoints` lists every function that answers requests, with its method, its whole address and what is around it. This reports everything that anybody can change without a login:

```rust
use zeroday::sdk::{Findings, ProjectCx};

fn check_project(cx: &ProjectCx, out: &mut Findings) {
    for endpoint in cx.endpoints() {
        let has_login = endpoint.has_input("crate::auth::User")
            || endpoint.is_behind("crate::auth::require_login");
        if !endpoint.method().only_reads() && !has_login {
            out.report(endpoint.code(), format!("anybody can call {endpoint}"));
        }
    }
}
```

It knows axum with `utoipa-axum` and `aide`, actix, rocket and warp, and the usual parts of poem and salvo. The router can go through variables, structs and other functions, also in other files.

| You want to know | Use |
|---|---|
| Which function or closure answers | `handlers()`. Empty if it is from a library, or if zeroday does not know it |
| The method and the address | `method()` and `path()`, such as `/api/users/{id}`. `pattern()` is `/api/users/{}`, to find two that are the same. It only leaves out the names, so `/{id}.json` and `/{id}.xml` stay different, and `/{id:[0-9]+}` is `/{:[0-9]+}` |
| Whether it has an input such as `user: User` | `has_input("crate::auth::User")`. It also counts in `Extension`, `ReqData`, `Arc`, `Box`, `Rc` and tuples. Not in others such as `Option<User>` or `Json<User>`, because that can be anybody |
| Whether a layer or `wrap` keeps others out | `is_behind("crate::auth::require_login")`. Not if it is only data, as in `Extension(auth)`, if it can be left out, as in `auth.unless("/open")`, or if a function of yours gets it as an input |
| Everything around it, such as a layer, a guard or the state | `layers()`, from the inside to the outside |
| Whether two are in the same server | `server()` |

In axum, warp and poem, a layer is only around the routes that come before it, and zeroday goes by that. In the others the order does not matter.

If it cannot know something, it says so, and a rule should not count that as good news:

- `path()` has a `{?}` for each part that it does not know, and `/*` for everything below an address. The `{?}` is also in the texts of `possible_texts()`, and a rule can compare with it as `UNKNOWN`.
- `method()` can be `Any`, or `Unknown`. `only_reads()` is `false` for both.
- `possible_layers()` has what is only sometimes there, such as a layer in an `if`, but at most 100. If a method of yours adds the route and zeroday cannot tell what else it does, the call of that method is in there too. `is_behind` does not count those.
- `is_served()` is `false` if it does not see where the server starts. Then there can be more in front of the address, and more layers.
- The list is sorted by the place in the files, and not by the order in which a server looks at its routes. In actix the first one that fits wins, so there a `/{name}` can hide an `/about` that comes after it. zeroday does not tell you that.

It does not find a server that a macro of a library makes. A router of your own is found if a method such as `app.get("/a", load)`, with the address first, stores the function or gives it to a router of a library. Your own functions around a `get(load)` are followed too, as in `route("/a", read(load))` with a `fn read<H>(run: H) -> MethodRouter { get(run).layer(limit) }`, also if a `macro_rules!` makes them. But if yours puts the function into a closure, as in `get(move |r: Request| async move { run(r).await })`, `handlers()` has that closure and not `load`.

### What a visitor can read

The answer is what the functions of an endpoint return, and `value_of` stands for that. This finds every way of a password to a visitor:

```rust
use zeroday::sdk::{Findings, ProjectCx, Taint, field, value_of};

fn check_project(cx: &ProjectCx, out: &mut Findings) {
    let endpoints = cx.endpoints().into_iter();
    let handlers = endpoints.flat_map(|endpoint| endpoint.handlers());
    let shown = Taint::new()
        .source(field("crate::User::password"))
        .sink(value_of(handlers))
        .through_errors();
    for route in cx.taint(shown) {
        out.report_route(&route, "a visitor can read this password");
    }
}
```

`through_errors` is for a function that returns `Err((StatusCode::BAD_GATEWAY, text))`, because a visitor reads that too. Without it, only what is in the `Ok` counts. The text of your own error only has what it shows, so nothing of the `text` is in `e.to_string()` after `#[error("try again")] Failed(String)`. If a handler returns the error itself, look at its `into_response`: zeroday does not know if that shows the text or only writes it to a log.

## Follow data

A rule can follow data from where it comes in to where it does harm, through all functions of the project:

```rust
use zeroday::sdk::{Findings, ProjectCx, Taint, call, parse_to_number, web_request_params};

fn check_project(cx: &ProjectCx, out: &mut Findings) {
    let sql = Taint::new()
        .source(web_request_params())
        .sink(call("sqlx::query").arg(0))
        .cleaned_by(parse_to_number());
    for route in cx.taint(sql) {
        out.report_route(&route, "text from a request becomes part of a SQL command");
    }
}
```

The issue then lists each step on the way. zeroday reports too much on purpose, and goes by these rules:

- **A check counts if it is in the `if` itself, or in a function of yours**, as in `if is_known(&x)` or `check(&x)?`. The answer can also be in a variable first, as in `let ok = is_known(&x)`. The values have to be written in the code, as in `ALLOWED.contains(&x)`, `x == "name"`, `matches!` or a `match`. Name other checks with `trusted_check`, or ask the AI model. That takes a call, a macro, `a == b` or `a != b`. It does not take a comparison such as `count > 0`. For that, take the `uses()` of each of the `cx.minimums()` that `is_not_zero()`, and give them to `.cleaned_by(value_of(fine))` if there are any.
- **If only a large number does harm, say so with `cleaned_by(value_of(cx.limited_numbers()))`.** Then a number is safe after `if count > MAX { return; }` or `check(count)?`, and in `count.min(MAX)`. The maximum has to be written in the code. For how long a text is, as after `if name.len() > MAX { return; }`, there is `cx.limited_texts()`. That is for how long a list is too, unless its items are texts or lists.
- **If letters and digits cannot do any harm, say so with `safe_letters`.** After `.safe_letters("_")`, a text is safe if the code looks at each letter first, such as with `x.chars().all(|c| c.is_alphanumeric() || c == '_')` or a `filter`.
- **What comes out of a hash such as `Sha256` is safe**, because nobody can choose it. So is text from `hex::encode` or base64, which has no quotes, spaces or dots.
- **What a database finds is not what you searched for.** After `db.query_row(sql, [id], |row| row.get(0))`, the result does not count as the `id`, unless the SQL has a `RETURNING`. This works for rusqlite, postgres, mongodb and redis.
- **Each field of a struct or tuple counts by itself**, and `user.name = x` replaces the old name. The items of a list count together, but not their fields. That is the same for the values of a map, and its keys count apart from them, if zeroday knows the type of the map. A clone has its own texts and numbers, and shares only what is in an `Arc` or the like. A library that writes over a whole list takes the old data away too, as in `random.fill_bytes(&mut key)` or `key.copy_from_slice(other)`. If it can fail, the function has to stop then, as in `file.read_exact(&mut key)?`. For others, use `cleaned_by(method("refill").arg(0))`.
- **If data goes into a function that zeroday cannot read**, it guesses that the data comes out again, and the step says so.

It still misses

- data that goes through another server, or a function that is stored in a table
- data that goes through an error, as in `Err(format!("no {name}"))`. A rule can ask for it with `.through_errors()`, and then the `Ok` and the `Err` count by themselves. Even then, it does not see an error that your own `macro_rules` returns, one that a library makes, as in `BadNameSnafu { name }.fail()`, and one in a `Result` that goes through a channel or `partition(Result::is_ok)`
- a method that could be one of more than 16, because nobody wrote down the type. `problems` in the manifest says so, and [an index](results.md#fewer-guesses-with-rust-analyzer) avoids that
- data that a handler sends to a worker through a channel in the state of the server, as in `state.jobs.send(Job::Run { query })`
- data that one function puts into a field and another one reads, if no code of the project calls both. That is common in a library, where `Header::read` fills `end` and `Header::size` uses it. A rule of yours can follow it with [`through_fields()`](#data-in-fields), which finds more, but also more that is wrong
- a variable that your own `macro_rules` makes, as in `keep!(name, input)`
- sources and cleaners in your own `macro_rules`, and calls in there to your own functions that lead to a sink. Name such a macro in the rule, as in `.sink(call("crate::save!"))`. `problems` lists macros where the called function is an input

### Data in fields

With `through_fields()`, data that some function puts into a field is in that field for every function that gets the type. So this finds `ping` if clients without a timeout are the source, although no code of yours calls both:

```rust,ignore
use axum::{Router, extract::State, routing::get};

struct App { http: reqwest::Client }

fn main() {
    let app = App { http: reqwest::Client::new() };
    axum::serve(listener, Router::new().route("/ping", get(ping)).with_state(app));
}

async fn ping(State(app): State<App>) { app.http.get(URL).send().await; }
```

- **Who gets an `App`** is every function with one in its inputs. It can be in the state of a web server, such as `State<App>`, `Extension<Arc<App>>` or `web::Data<App>`, in any other type of a library, such as an `Option`, a lock, a list or a cache, or in a field or a case of another type of yours. A `Json<App>` is none of them, because that comes from a visitor. Neither is a `Sender<App>`, which only takes one, or an `Id<App>`. Any other type counts if it names an `App`, even a `Box<dyn Store<App>>` that has none.
- **What fills a field** is the result of a function, an input that it changes, and what it gives to a library, as with the `app` in `main`.
- **An answer is not what you asked.** A client leads to an answer, to the token in it, and from there to everything that has a token. So a field is left out if a function that zeroday cannot read only borrows a client, a pool or a connection, as in `Token { text: code.exchange(&client).await }`. In `Retry::from(&client)` and `client.with_timeout(3)`, it is still the client. The name decides: a type of a library that ends in `Client`, `Conn`, `Connection` or `Pool` is one, and so are a few others such as a `kube::Api`. A type of a library that you only make with a client is one too, as in `Users::new(&client)`, unless the variable is `mut`. That is wrong for data with such a name, for example a `StringPool`. Every other type is data, also one that zeroday does not know, so `response.text().await` fills a field. From one field on to the next, no guess counts at all.
- **For no guesses at all**, also on the way to the first field, look at `route.guesses()` or add `unknown_is_clean()`.

It does not know which `App` it is, or if somebody looks at the field in between. If several sources fill one field, only the one with the shortest route is reported.

It misses:

- a type parameter, as in `fn load<A: HasClient>(app: &A)`, and a value in a `static`
- a function that makes the value, as in `make: impl Fn() -> App`
- a value that is more than three fields away from the input, as in `app.settings.db.login.url`. An item of a map or a tuple and the value in a case of an enum count as one more field, so `app.users[name].login.url` is too far too
- a whole value that is made out of data, as in `let conf: Conf = serde_json::from_str(&text)?`. Nobody knows which field has what, so none is filled. Use `field("crate::Conf::url")` as the source if you need it

It can also find too much. If you have a `Page<T>`, data in a field of a `Page<User>` is also in that field of a `Page<Shop>`. If types hold each other, as in a syntax tree, an input can have more than 20 fields with data. Then zeroday only tells those apart that the function names, or a short one that it calls, and it finds too much rather than too little.

### Say what is dangerous in your project

Name a `source`, a `sink`, or something that makes data safe with `cleaned_by`:

| What you mean | How to say it |
|---|---|
| A function | `call("sqlx::query")`, or `call("crate::db::run")` for your own. In a sink, add `.arg(0)` for one of its arguments. For a function that we know, a sink also has those like it in other libraries. `only_named_sinks` turns that off. `std::fs::File::open` stands for all that read a file, and `std::fs::File::create` for all that change one |
| A method, whatever type has it | `method("execute")` |
| A macro | `call("tracing::info!")` |
| Every call that does something, in any library | `calls_that(SEND_REQUEST)`, only as a sink. Also `RUN_SQL`, `READ_FILE`, `WRITE_FILE`, `RUN_PROGRAM`, and [those of your own](#say-what-a-library-does) |
| A field | `field("crate::User::email")`, or `field("crate::Token::0")` if it has no name. As a source, this is also every value with a `User` in it, if all of it goes into code that zeroday cannot read, as in `log(&app)` |
| What a function returns, or a call gives back | `value_of(code)`, with code that you find yourself. Errors only count with `.through_errors()` |
| Anything else, or what goes into a call | `any_of(code)`, with code that you find yourself. For the value of a call, such as `load(id)` in `load(id).len()`, use `value_of` |
| **Only as a source** | |
| What a visitor of a website sends | `web_request_params()` |
| A whole number out of a file, a connection or bytes, as in `r.read_u32::<LE>()`, `data.get_u8()` and `u32::from_be_bytes(..)` | `numbers_read()`, or `numbers_read().larger_than(65_535)` if small ones do no harm |
| An input with some type, also inside of another one such as `Option<&SignedJson>` | `input_of_type("crate::web::SignedJson")` |
| The inputs of functions that you find yourself | `inputs_of(functions)` |
| Everything that others can give to your library | `public_inputs()` |

To find code yourself, use `cx.find`. This reports if the email of a user ends up in a log:

```rust
use zeroday::sdk::{Kind, ProjectCx, Taint, any_of, field};

fn leaks(cx: &ProjectCx) -> Taint {
    // Every `info!` that is not in `src/audit`.
    let logs = cx.find(|code| {
        let is_info = matches!(code.kind(), Kind::Macro { .. }) && code.name() == "info";
        is_info && !code.is_in("crate::audit")
    });
    Taint::new()
        .source(field("crate::User::email"))
        .sink(any_of(logs))
}
```

**A mistake here can hide bugs.** Look at `problems` in the manifest, or in a test at `zeroday::check(rule).file("src/lib.rs", code).problems()`. If the test has no code for what makes data safe, use `source_and_sink_problems()`.

- **A typo finds nothing, and that looks like good news.** `problems` lists the names and code that zeroday did not find in your project, but not a typo in the name of a library or in `method`.
- **If you call something safe that is not, it hides bugs.** The manifest lists `cleaned_by`, `trusted_check`, `safe_letters`, what `with_taint` removes, and some others. `scan --strict` ignores them, and comments that ignore an issue. It does the same with a [library file](#say-what-a-library-does).
- **In `cleaned_by` and `trusted_check`, use the full name of your own functions**, such as `crate::files::safe_join` or `crate::Text::clean`. A short name or `method("clean")` does not work for them. For a method, the code also has to say which type it is called on. If `method("build")` means the one of a library, but you have a `build` too, it only counts where the value surely comes from a library. `problems` names the first call where it does not.
- **Your own method can be missed as a source or sink**, if the code does not say which type it is called on. zeroday then goes by the name, but not if the standard library has it too, such as `next`, or if more than 16 of your methods fit. `problems` lists the latter.
- **Report every route that you get.** If there are thousands, a rule only gets the shortest ones, so one that picks some of them can miss a bug. Change the source or the sink instead.

### Add to a rule that is already there

You can tell any rule that follows data about your own code:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Adjust, ArchivePath, SqlInjection};
use zeroday::sdk::call;

fn main() -> std::process::ExitCode {
    zeroday::run(plugins![
        ArchivePath.with_taint(|_, taint| taint.cleaned_by(call("crate::files::safe_join"))),
        SqlInjection.with_taint(|_, taint| taint.sink(call("crate::db::run_raw").arg(0))),
    ])
}
```

If the message is wrong after that, for example because of another `source`, change it with `with_message`.

### Say what a library does

zeroday cannot read the code of your libraries. It knows the common ones, and for all others it guesses that data comes out as it went in. If you use one that it does not know, describe its calls once, and every rule that follows data knows them:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{RequestForgery, SqlInjection};
use zeroday::sdk::{Library, RUN_SQL, adds, passes_nothing_on, passes_on, safe_for, sends_to};

fn billing() -> Library {
    Library::rust("billing")
        // `client.fetch(url)` asks another server. Argument 0 is the client, so the address is 1.
        .method("billing::Client::fetch", sends_to(1))
        // `billing::quote(text)` gives a text that can do no harm in a database.
        .call("billing::quote", passes_on(0).and(safe_for(RUN_SQL)))
        .call("billing::count", passes_nothing_on())
        // `bill.add(line)` puts the line into the bill.
        .method("billing::Bill::add", adds(1).to(0))
}

fn main() -> std::process::ExitCode {
    zeroday::run_with(plugins![SqlInjection, RequestForgery], [billing()])
}
```

**Arguments count from 0, and the value before a dot counts too.** In `billing::quote(text)`, the `text` is 0. In `client.fetch(url)`, the `client` is 0 and the `url` is 1, also if somebody writes `billing::Client::fetch(&client, url)`. In `billing::log!("{}", name)`, the text is 0 and the `name` is 1. Only a rule counts in another way: there `.arg(0)` is the `url`.

| What a call does | How to say it |
|---|---|
| Something dangerous with argument 1 | `sends_to(1)` for an address, or `does(RUN_SQL, 1)`. The others are `READ_FILE` and `WRITE_FILE` for a path, and `RUN_PROGRAM` |
| Something that only your rules care about | `does(SPEND_MONEY, 1)`, with a `const SPEND_MONEY: Concept = Concept::new("spend-money")`. A rule asks for it with `calls_that(SPEND_MONEY)` |
| Of its arguments, only number 0 is in the result | `passes_on(0)`. For two, `passes_on(0).and(passes_on(2))` |
| None of its arguments is in the result, which is a number of rows, for example | `passes_nothing_on()` |
| Its result can do no harm in a database, but still in an address | `safe_for(RUN_SQL)`. For an address, that is `safe_for(SEND_REQUEST)`, for a program `safe_for(RUN_PROGRAM)`, and for a path both `READ_FILE` and `WRITE_FILE` |
| Its result can do no harm after the `?` of an address | `safe_in_url_query()` |
| It puts argument 1 into argument 0, and changes no other one | `adds(1).to(0)` |
| It empties argument 0, or writes something new over it | `empties(0)` |
| Not the danger that zeroday knows | `does_not(SEND_REQUEST)`. If a rule names the call itself, it still counts there |
| Its result has a type that matters | `returns("billing::Client")`, or `returns("Result<billing::Bill, billing::Error>")`. For what somebody writes in `load::<Bill>()`, `returns("<T> -> Vec<T>")` |
| It gives back the value before the dot, at most with another error | `gives_itself()`, as for `client.with_timeout(3)` or `.context("..")` |

- **Write the full name that a `use` in your code has**, without an `as`. That is `billing::Client::fetch`, and not `billing::client::Client::fetch`, where the library defines it. If your code uses both, write an entry for each. The name in `Library::rust("billing")` is only for messages.
- **Your own functions work too**, as `crate::text::clean`, and a macro as `billing::log!`. If several packages of a workspace have a `crate::text::clean`, write the name of the package in place of `crate`.
- **Write types with their full names too.** Only those that Rust always knows are short, such as `Vec` and `u64`. zeroday then knows what the methods of the result do, and that a number can do no harm. This is only for libraries, because zeroday reads the types of your own functions. The docs of `returns` show everything that can be in there, and the scan stops if it cannot read one.
- **What can hide a bug only counts if it surely is this call.** So the whole name has to fit, and for a method the code has to say the type of the value, as `client: billing::Client` or `billing::Client::new()` do. After a `use billing::*`, that only works for functions and macros.
- **A danger also counts if nobody knows the type**, or if it is another one of the library. So for a trait, `billing::Fetch::fetch` is enough. Names that many types have, such as `get`, need a value that comes from the library.
- **A library can add methods to types of others**, as in `sql.run_on(&db)` on a `String`. Write the trait, as in `billing::Run::run_on`. It counts in code that imports the trait. To make something safe, that has to be `use billing::Run` and not one with a star, and the type has to be from the standard library.
- **An entry only changes what it speaks about.** After `passes_nothing_on()`, a dangerous call in the function is still reported, and so is what it writes into its other arguments.
- **Types that cannot do harm**, such as an ID, go into `.harmless_types(&["billing::Id"])`. That counts for the first six of our rules, and for your own with `.cleaned_by(parse_to_number())`.
- **What a rule says counts first**, then your library files, then your code, then what zeroday knows.
- **All that you say about one call is in one place.** If two entries have the same name, the scan stops. If a call has two names with an entry for each, `problems` says so, and only what both say can hide something.
- **`safe_for` only works if zeroday knows what every sink of the rule does.** It knows that for the calls in our library files and in yours. So if your rule has the sink `call("crate::db::run_raw").arg(0)`, add `.call("crate::db::run_raw", does(RUN_SQL, 0))`. It does not work for a sink that is a macro or has no `arg`, or for one with `method` or `any_of`. Of our rules, it works for `sql-injection`, `path-traversal`, `command-injection` and `request-forgery`.
- **`safe_for` is only about the rules for that danger.** For all others, everything that the call gets is still in its result. If that is only the `text` in `billing::quote(text, mode)`, also say `passes_on(0)`.
- **A macro can stand for plain code**, see [below](#say-what-a-macro-means).
- **You cannot say where data comes from, or how a web framework works.** To follow what a library reads from a visitor, name its type in the rule, as in `.source(input_of_type("billing::Form"))`.
- **A list that several functions share** only keeps what `adds` puts into it inside the function with that call. In `fn fill(list: &billing::List, text: &str) { list.put(text); }`, the caller does not see the text. Describe `crate::fill` with `adds(1).to(0)` too.

**A mistake here can hide bugs in all rules.** The manifest lists everything that can, and `scan --strict` ignores it. Only a type in `returns` still counts there, to find more dangers. `problems` lists what does nothing, such as names that nothing in the project has, calls that are never sure, numbers of arguments that no call has, or a typo in a concept or a type.

Test a file together with a rule, with `zeroday::check(RequestForgery).library(billing()).file("src/lib.rs", code).finds(1)`.

#### Say what a macro means

zeroday never runs a macro. It knows `assert!`, `ensure!`, `ready!` and other common ones, and for the rest it only sees a call with some inputs. So if a check of yours is in a macro of a library, nothing knows that the function ends there. Say what code it stands for:

```rust,no_run
use zeroday::sdk::Library;

fn billing() -> Library {
    Library::rust("billing")
        // `billing::check!(user.is_admin(), "only for admins");`
        .macro_means(
            "billing::check!($ok, $message..)",
            "if !$ok { return Err($message); }",
        )
        // `let bill = billing::get!(load(id));`
        .macro_means(
            "billing::get!($bill)",
            "match $bill { Some(bill) => bill, None => return Err(()) }",
        )
}
```

- **The code can only have** the inputs, `if`, `else`, `match`, `return`, `panic!`, `==`, `!=`, `!`, `Ok`, `Err`, `Some`, `None`, blocks, and names such as `Poll::Pending`. For everything else, the scan stops and says what is wrong.
- **Leave out what does not matter.** If the macro makes its error with `Error::new($message)` or `$message.into()`, write `Err($message)`. `==` and `!=` only compare inputs, so a check against a fixed text cannot be in there. The last arm of a `match` counts as the one for everything else.
- **An input runs once**, where the code first names it. `$message..` stands for all inputs that are left, also for none. For an input that the code does not need, write `$_`. It still runs, before all others.
- **`if cfg!(debug_assertions) { .. }`** is for a check that not every build has. zeroday does not trust that one.
- **Your entry counts before ours**, also for a macro that zeroday knows. It is either `macro_means` or a `call` with the same name, and not both. If a macro has two names and the entries do not say the same, none of them counts, and `problems` says so.
- **Nobody knows the type of what it gives.** After `let bill = billing::get!(load(id));`, a rule about a method of `bill` may not find the call. If that matters, write `let bill: Bill = ..` in your code.
- A macro of your own in this project works too, as `crate::check!`. zeroday reads many of those by itself, so first look if you need it.

## Ask the AI model

Some false alarms need judgment. A rule can add a question to what it reports:

```rust,ignore
out.report(call, "unwrap can crash while serving a request")
    .dismiss_if_yes("guarded", "Does `function` make sure that the value in `matched` is present?");
```

The model is [Jev](https://docs.typesafe.ai). To use it, set a key from [OpenRouter](https://openrouter.ai):

```bash
export ZERODAY_API_KEY=...
```

It sees the function around the issue, or the last three on its route with a list of all steps, and [other code that matters](results.md#code-that-matters-for-the-answer). It answers with a number from 0 for no to 1 for yes. At 0.8 or more the issue above is dismissed, at 0.3 or less it stays open, and anything between needs a review.

**A new rule is on trial, and so are the built in ones.** The model cannot dismiss their issues, because a bad question could hide a real bug. It can only mark them for review, or as [`unlikely`](results.md#issues-that-are-probably-wrong). To trust it, give it examples of real bugs and safe code, try them with `check-questions`, and return `Trust::Trusted` from `trust`, as in the [rule guide](../template/.claude/skills/write-zeroday-rule/SKILL.md).

Answers are saved in `~/.cache/zeroday`, and deleted after 30 days without use.

`ZERODAY_MODEL` picks another version of the model, and `ZERODAY_API_URL` another address. The limits above were tested with `typesafe/jev-1.16`.

### Change the limits

`with_limits` changes them for one rule or for all of them:

```rust,no_run
use zeroday::plugins;
use zeroday::rules::{Adjust, PathTraversal, SqlInjection, with_limits};

fn main() -> std::process::ExitCode {
    let rules = plugins![
        PathTraversal,
        SqlInjection.with_limits(|limits| limits.dismiss_at(0.9)),
    ];
    zeroday::run(with_limits(|limits| limits.max_steps(80), rules))
}
```

| Limit | Normally | What it changes |
|---|--:|---|
| `dismiss_at` | 0.8 | How sure the model has to be to dismiss an issue. At least 0.7 |
| `report_at` | 0.3 | At this or less, the issue is `open` |
| `unlikely_at` | 0.7 | How sure it has to be that the way is wrong, which makes an issue [`unlikely`](results.md#issues-that-are-probably-wrong). At least 0.7 |
| `max_steps` | 50 | With more steps, an issue is `unlikely`. From 2 to 200. With `--strict`, a lower number counts as 50 |
| `max_functions` | 3 | If the rule follows data, how many functions on the way it sees, from the end |
| `max_characters` | 48,000 | How much code it sees at first, from 10,000 to 100,000. If not all functions fit, it sees fewer. If even the last one does not fit, the issue is `untriaged` |

Too many false alarms? Lower `max_steps`. Do you want to see everything? Raise it. We picked these numbers with issues from our [benchmark](../bench/README.md) that AI agents had judged, so your project can need other ones. A rule of your own can also return its limits from `limits`.

## Make a rule better

When a rule is wrong, tell your AI agent why. This prompt is for Claude Code:

> Follow zeroday/.claude/skills/improve-zeroday-rule/SKILL.md. The issue admin-permission-8532686e is a false alarm, because this function is only called after the check.

It turns what you say into a test, changes the rule, and makes sure that it still finds the real bugs. It can also learn from all [comments that ignore an issue](results.md#ignore-one-issue). You can follow the [instructions](../template/.claude/skills/improve-zeroday-rule/SKILL.md) by hand too.
