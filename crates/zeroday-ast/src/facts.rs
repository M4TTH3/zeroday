//! Everything a library file can say about a call, a type or a package besides what rules look
//! for. See [`crate::Library`].

/// Which of its arguments are in the result of a call. For a method, argument 0 is the value before
/// the dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passes {
    /// All of them.
    All,
    /// None, as for `list.len()`.
    Nothing,
    /// Only the first one, which is `x` for `x.get(name)`.
    First,
    /// The first two, which are `x` and `a` in `x.name(a, b)`.
    FirstTwo,
    /// The first and the last one, as in `app.nest("/a", other)`.
    FirstAndLast,
    /// What was in the first one before. The others are in there now.
    Old,
    /// What its closure gives back.
    Closure,
    /// The same, or its second argument, which is the `other` in `x.map_or(other, f)`.
    ClosureOrOther,
    /// Only these.
    Only(Inputs),
}

/// Some of the arguments of a call, by number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs(u32);

impl Inputs {
    /// Only this one.
    ///
    /// # Panics
    ///
    /// If no real function has so many arguments.
    #[track_caller]
    pub fn one(number: usize) -> Self {
        assert!(number < 32, "a call has no argument number {number}");
        Inputs(1 << number)
    }

    /// The arguments that are in one of both.
    pub fn and(self, other: Inputs) -> Self {
        Inputs(self.0 | other.0)
    }

    /// Their numbers, with the smallest first.
    pub fn numbers(self) -> impl Iterator<Item = usize> {
        (0..32).filter(move |number| self.0 & 1 << number != 0)
    }
}

/// What a method of a map does. The keys have a place of their own in it, because a name that
/// somebody looks up does not end up in what is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InMap {
    /// `map.insert(key, value)` puts both in there, and gives the old value.
    Puts,
    /// `map.get(key)` and `map.values()` only give values.
    Values,
    /// `map.keys()`
    Keys,
    /// `map.entry(key)`, which also has the key.
    Entry,
    /// `cache.get_or_insert(key, make)` puts both in there if there is none, and gives the value.
    Fills,
    /// `let (key, value) = map.remove("a")?` of a `DashMap`.
    Pair,
    /// `cache.push(key, value)` of an `LruCache`. It puts both in there, and gives an old pair.
    Swaps,
    /// `item.key()` for an `item` of a `DashMap`.
    KeyOfItem,
    /// The same for `item.value()`.
    ValueOfItem,
}

impl InMap {
    /// Whether something new can be in the map after it.
    pub fn puts(self) -> bool {
        matches!(
            self,
            InMap::Puts | InMap::Fills | InMap::Swaps | InMap::Entry
        )
    }
}

/// What a method does with the data and the error of a `Result`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfResult {
    /// It only gives the data, as `unwrap` does.
    Data,
    /// It only gives the error, as `unwrap_err` does.
    Error,
    /// A function gets the data, and the error stays, as in `and_then`.
    WithData,
    /// A function makes something else out of the error, as in `unwrap_or_else`.
    InsteadOfError,
    /// A function makes another error out of it, as in `map_err`.
    OtherError,
    /// A function only looks at the error, as in `inspect_err`.
    SeesError,
    /// One function gets the error, and the other one the data, as in `map_or_else`.
    Both,
    /// The argument is the error, or a part of it, as in `ok_or` and `context`.
    AddsError,
}

/// One more thing about a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CallFact {
    // What the result is, next to the value before the dot.
    /// It has the same fields. The value can also be in a list, a `Box` or an `Option`, because we
    /// do not tell those apart from what is in them. `map.get(key)` is none of them, because it
    /// only gives the second part of a pair.
    SameFields,
    /// It has the same parts, or some of them, as after `list.filter(..)`.
    SameParts,
    /// It is an item of a list, as it is. That of a map is only a part of what it holds.
    Item,
    /// It is the value before the dot again. In a `Result`, the error can be another one.
    GivesItself,
    /// It is a whole number out of bytes, and whoever made those can choose it.
    ReadsNumber,
    /// It is the same value in another form, as after `name.as_str()`.
    View,
    /// It is the same text, or something about it, and the call does not change it.
    OnlyShows,
    /// It has all characters of a text, as after `name.chars()`.
    Letters,
    /// It is a copy, if there is no pointer such as an `Arc` in it.
    Copy,
    /// It is another way to the same data, if that can change without `mut`.
    SamePlace,
    /// It is a part of it, and not a copy. After `let mut all = list.drain(..)`, a change of `all`
    /// changes `list`.
    Part,
    /// The same, but with all of it, as after `text.as_mut()`.
    Whole,
    /// The same, for something that is not `mut`, as after `users.lock()`.
    Opened,
    /// Only something about it, such as how long it is.
    Describes,
    /// What the builder before the dot is for, as after `Client::builder().build()`.
    Built,
    /// One of many that wait there, as after `names.next()`. If the value before the dot is a
    /// client, a server gave it.
    Next,
    /// A number and an item of the value before the dot, as after `list.enumerate()`.
    Numbered,
    /// A tuple with one part for each argument, as after `a.zip(b)`, `join(a, b)` and `join!(a, b)`.
    SideBySide,
    /// What was there before, as after `map.insert(key, new)`.
    OldOne,
    /// Only the value, for an entry of a map such as `map.entry(key).or_default()`.
    OnlyValue,
    /// The key, for an item of a map.
    KeyToo,

    // What it changes.
    /// It puts what it gets into the text or list before the dot.
    Fills,
    /// It puts what it gets into something that changes without `mut`, such as a `RefCell`.
    FillsShared,
    /// It gives what it gets to somebody else, such as a channel.
    Sends,
    /// What goes in or comes out is a whole item with all its fields, as with `list.push(user)`.
    WholeItem,
    /// It takes out everything that was in there.
    Empties,
    /// It puts something new in the place of what it gets first, as `std::mem::take` does.
    PutsNew,
    /// It writes over all of the list before the dot.
    WritesOverIt,
    /// It writes over all of the list that it gets with a `&mut`, as `random.fill(&mut key)` does.
    WritesOverInput,
    /// That can fail, and then the list still has what was in it.
    CanLeaveOld,
    /// Other types have a method with this name too, as in `form.fill(name)`. So the value has to
    /// be a list.
    NeedsList,
    /// Its second argument only says how long something is.
    LengthSecond,

    // What it runs, and what it is for.
    /// It runs a closure or a future, or makes it easier to do so, and gives what comes out.
    Runs,
    /// It runs the function that it gets right there. That is also so for everything that gives
    /// what a closure gives.
    RunsHere,
    /// Its closure gets the rows that a database found, and nothing that somebody searched for.
    Rows,
    /// It only puts a value into something else, such as a `Box`.
    Wraps,
    /// The one of the standard library has no inputs. With some, it is another one.
    TakesNothing,
    /// The one of the standard library only gets a closure or a constant. With data, it is another
    /// one.
    TakesCode,
    /// It does something else on other types. `map.get(key)` gives something from the map, but
    /// `client.get(url)` can give anything.
    ManyMeanings,
    /// It finds something by its key, and does not give back the key.
    LooksUp,

    // Macros. They get code and not values.
    /// It always runs all of its inputs, right where it is. Another one may run them later or not at
    /// all, as `debug!` does.
    RunsInputs,
    /// It only looks at its inputs, and puts nothing into them. What it gives can have all of them
    /// in it, as with `format!`.
    OnlyLooks,
    /// It makes a text of its inputs, as `format!` does.
    ShowsInputs,
    /// What it gives has the inputs in it, and not a copy or a reference.
    KeepsInputs,
    /// It only borrows its inputs, so they are still there after it.
    BorrowsInputs,
    /// It gives a list with its inputs as the items, as `vec![a, b]` does.
    ListsInputs,
    /// It gives values for the command of a database. The rows that this finds do not have them.
    ListsParams,
    /// It makes an error out of its inputs.
    MakesError,
    /// It always ends the function with an error that is made of its inputs.
    Fails,
    /// It always ends the function with a panic.
    Panics,
    /// Another library can have one with this name that does something else.
    OnlyFromStd,

    // Databases.
    /// It gets a whole command. Its other arguments go to the database apart from that, so nothing
    /// dangerous comes out.
    Command,
    /// It gets only the connection, as in `users.load(&mut db)`.
    RunsOn,
    /// It starts a query that somebody builds. The `execute` of that gets the connection.
    StartsQuery,
    /// It asks somebody else, such as a database or the next function that answers a request. What
    /// comes out is not what the visitor sent.
    Asks,

    // Letters.
    /// It writes anything as letters and digits, so nobody can put a `..`, a quote or a space in
    /// there.
    OnlyLetters,
    /// It escapes every letter that means something in an address. It still leaves `..` and the
    /// names of hosts as they are.
    Escapes,
    /// It tells if a character is a letter or a digit.
    IsKindOfLetter,
    /// It gets a path and gives something else, such as what is in the file. That is not from whoever
    /// chose the path, unless visitors can send files.
    AtPath,

    // Web servers.
    /// We only know this name from servers and a few libraries. Your own method can well have the
    /// same one.
    OfServers,
    /// It turns a value into the answer of a web server.
    Answer,
    /// Without inputs, it gives something that the server has, by the type in its `<>`, as in
    /// `depot.obtain::<App>()`.
    ByType,
    /// What the server itself keeps, and nothing of the visitor.
    OfServer,
    /// It puts another router into this one, as its last argument.
    TakesRouter,
    /// It only sets up what is done with each request.
    Middleware,
    /// It gives the state of the server to a function that it gets.
    GivesState,
    /// It makes a request, out of nothing or out of its first argument.
    NewRequest,
}

/// One more thing about a type, or about the functions of a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TypeFact {
    /// It cannot hold text that a visitor chose.
    NoText,
    /// The same if that is so for what is in it.
    NoTextIfInside,
    /// Its methods do what those of the standard library do.
    LikeStd,
    /// Every method of it is its own. A `Mutex` gives you what is in there, but a `Vec` does not.
    OnlyItsOwn,
    /// It has data that a method such as `map.insert(name)` changes without `mut`. A `Mutex` is
    /// none of them, because its data only changes after a `lock()`.
    Shares,
    /// It needs a `lock()`, or is a channel. Functions that make one count too.
    Locks,
    /// All of its items have the same fields.
    List,
    /// It is a map, and has the same methods as all others.
    Map,
    /// The same if the code says what the values are. A `Cache<User>` can also be for only one
    /// user.
    MapOfTwo,
    /// What the map gives for a key also has that key, as in `map.get("a")?.key()`.
    KeepsKeys,
    /// Every method gives the same value back, as with `Command::new("ls").arg("-l")`.
    Builder,
    /// It does a job and is no data by itself, such as a client.
    Client,
    /// It is no client, though its name ends like one, such as the header `Connection`.
    NoClient,
    /// It only holds texts, numbers, and lists and maps of those.
    OnlyData,
    /// It names another type that it only gets, or that is somewhere else.
    OnlyNames,
    /// It is the address of a computer. That has no text, but it can be one that only the server
    /// can reach.
    Address,
    /// It is a connection to a database, though its name does not end like one.
    Connection,
    /// Its functions run the queries that somebody built.
    RunsQueries,
    /// It names a type that it only gets, but it also shows the last value or makes a receiver.
    ShowsLast,
    /// In its `Ok`, it has the rest of its input in front of the value.
    WithRest,

    // Web servers.
    /// It holds what a visitor sent, in every web framework.
    Request,
    /// The same, but many programs have a type of their own with such a name. So the code has to say
    /// which framework it is from.
    OftenOwn,
    /// The same, but only in this framework.
    OnlyThere,
    /// It holds one value that a visitor sent.
    OneValue,
    /// It holds what a visitor sent, whoever reads it.
    Sent,
    /// It holds what the server itself keeps.
    OfServer,
    /// It holds the state of the server, or a part of it.
    State,
    /// It is no request, whatever is in it.
    NoRequest,
    /// It holds the code that answers requests. We follow that code by itself, and it does not come
    /// out again.
    HoldsHandlers,
    /// It is from the package `http`, which servers and clients share. Many others have it under
    /// their own name too, as in `axum::http::Request`.
    OfHttp,
    /// It is an address. A client only has one in a function that answers no requests.
    HttpAddress,
    /// Servers and clients have it.
    ForBoth,
    /// Only servers have it. A client only gives it to a function that fills it in.
    ForServers,
    /// A request or an answer. What its body is says who has it.
    ByItsBody,
    /// Only clients have a body like this.
    ClientBody,
    /// All of the body is there. Most servers read it bit by bit.
    WholeBody,
}

/// What we know about a whole package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PackageFact {
    /// It lends out connections of other libraries.
    Pool,
    /// Its clients have a `query`, but that is not for a database.
    OtherClient,
    /// It runs futures or threads.
    Runtime,
    /// It is only for hashes. Nobody can choose what comes out of one, and it is mostly written as
    /// hex.
    Hashes,
    /// Its constants write anything as letters and digits, such as `BASE64_STANDARD`.
    Encodes,
    /// It is a web framework, or a part of one.
    Web,
    /// It is only for programs that answer requests.
    ForServers,
}
