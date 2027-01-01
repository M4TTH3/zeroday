use zeroday::plugins;
use zeroday::rules::{self, Adjust, Decision};
use zeroday::sdk::{
    Code, Concept, Example, FileCx, Findings, Kind, Limits, Literal, Plugin, ProjectCx,
    SEND_REQUEST, Taint, Trust, any_of, call, calls_that, field, input_of_type, inputs_of,
    parse_to_number, web_request_params,
};

use crate::libraries::SPEND_MONEY;
use crate::snippets::Snippets;

pub fn all() -> Vec<Box<dyn Plugin>> {
    let ask = |id| UnwrapInHandler {
        id,
        limits: Limits::new(),
        trust: Trust::Trusted,
        examples: true,
    };
    let strict = Limits::new().dismiss_at(0.95);
    let careless = Limits::new().dismiss_at(0.6);
    let mut all = plugins![
        ask("unwrap-in-handler"),
        ask("two-questions"),
        ask("unwrap-with-helper"),
        UnwrapInHandler {
            limits: strict,
            ..ask("strict-unwrap")
        },
        UnwrapInHandler {
            limits: careless,
            ..ask("careless-unwrap")
        },
        UnwrapInHandler {
            trust: Trust::Trial,
            ..ask("trial-unwrap")
        },
        UnwrapInHandler {
            examples: false,
            ..ask("blindly-trusted")
        },
        HardCodedKey,
        rules::Unwrap,
        rules::SqlInjection,
        rules::PathTraversal,
        rules::CommandInjection,
        rules::RequestForgery,
        rules::ArchivePath,
        Visitors("sends-data", SEND_REQUEST),
        Visitors("spends-money", SPEND_MONEY),
        Sql("sql-fast", Taint::fast),
        Sql("sql-normal", |sql| sql),
        Sql("sql-in-tests", |sql| sql),
        Sql("sql-precise", Taint::precise),
        Sql("sql-check", |sql| sql.trusted_check("crate::is_allowed")),
        TrustedSql,
        Renamed(
            "sql-list-adjusted",
            TrustedSql
                .with_limits(|limits| { limits.max_steps(120).max_functions(1).unlikely_at(0.9) })
        ),
        Renamed(
            "sql-list-two-steps",
            TrustedSql.with_limits(|limits| limits.max_steps(2))
        ),
        Renamed(
            "sql-list-short",
            TrustedSql.with_limits(|limits| limits.max_characters(10_000))
        ),
        Renamed(
            "too-many-steps",
            TrustedSql.with_limits(|limits| limits.max_steps(201))
        ),
        OwnNames,
        Handlers("own-data").with_taint(|_, taint| {
            taint
                .source(field("crate::User::bio"))
                .cleaned_by(call("crate::text::escape"))
        }),
        // Nobody has these.
        Handlers("own-data-typo").with_taint(|cx, taint| {
            taint
                .source(field("crate::User::boi"))
                .cleaned_by(any_of(cx.calls("crate::text::excape")))
        }),
        UnwrapInTests("no-data").with_taint(|_, taint| taint),
        // Takes away what the rule looks for.
        Visitors("sends-nothing", SEND_REQUEST).with_taint(|_, _| {
            Taint::new()
                .source(web_request_params())
                .sink(call("sqlx::query").arg(0))
        }),
        // Only the user knows what the sink does.
        Sql("own-sink", |_| {
            Taint::new()
                .source(web_request_params())
                .sink(call("crate::run_raw").arg(0))
        }),
        // Only looks at the database, and not at what a visitor sends.
        Handlers("own-data-less").with_taint(|_, _| {
            Taint::new()
                .source(field("crate::User::bio"))
                .sink(field("crate::Page::html"))
        }),
        Busy("busy-fast", Taint::fast),
        Busy("busy-normal", |taint| taint),
        Busy("busy-precise", Taint::precise),
        UnwrapInTests("unwrap-in-tests"),
        RawQuery,
        ReachesBoom,
        ListEndpoints,
        OncePerPlace,
        StripeInPayments,
        Decision::new("layers", "handlers must go through a service")
            .why("docs/decisions/007-layers.md")
            .strict_layers(["crate::handlers", "crate::services", "crate::db"]),
        Decision::new(
            "handler-names",
            "types in src/handlers must end with Handler"
        )
        .type_names("Handler$")
        .in_files("src/handlers"),
        Decision::new("no-recursion", "recursion is not allowed, use a loop").no_recursion(),
        Decision::new("no-module-loops", "move what both need into a third module")
            .no_module_loops("crate"),
        UnwrapInTests("unwrap-in-src")
            .in_files("src")
            .in_files("scr")
            .except_in("src/gen"),
        // Nothing is left for these.
        UnwrapInTests("nothing-left").except_in("src"),
        UnwrapInTests("nothing-in-docs").in_files("docs"),
        Decision::new("no-drop-in-docs", "no text like this")
            .no_text("DROP")
            .in_files("docs"),
        Decision::new("typo", "this checks nothing")
            .no_recursion()
            .no_use("crate::bd")
            .no_use("not_used_here")
            // These are there, but nobody uses them.
            .no_call("crate::old_log!")
            .no_call("crate::old::Level::Low")
            .no_use("crate::older")
            .layers(["crate::handlers", "crate::bd"])
            .strict_layers(["crate::handlers", "crate::sevrices"])
            .no_module_loops("crate")
            .no_module_loops("shop::wbe")
            .in_files("src/handlers")
            .in_files("src/handler")
            .in_files("tests"),
        TellingRecursion,
        Decision::new(
            "check-permission",
            "every handler has to check the permission"
        )
        .must_call("check_permission")
        .in_files("src/handlers"),
        AsksWrongNames,
        ApprovedOrders,
        NoDropTable,
        Broken,
        TooMuch,
        WrongExamples,
        LibraryExample,
        OneExample(
            "many-findings",
            "fn f() { a.unwrap(); b.unwrap(); c.unwrap(); }".into()
        ),
        OneExample(
            "long-example",
            format!("fn f() {{ a.unwrap(); {} }}", "b.go();".repeat(8_000))
        ),
        rules::OpenRedirect,
        rules::HugeAllocation,
        rules::PanicOnInput,
        rules::FixedTempFile,
        rules::SecretInLog,
        rules::IncompleteAddressCheck,
        rules::NoCertificateCheck,
        rules::EndlessNesting,
        rules::SendWithoutBound,
        rules::UninitializedMemory,
    ];
    let snippets = Snippets::all().into_iter();
    all.extend(snippets.map(|rule| Box::new(rule) as Box<dyn Plugin>));
    all
}

/// Like the built in rule, but it also wants to see tests.
struct UnwrapInTests(&'static str);

impl Plugin for UnwrapInTests {
    fn id(&self) -> &'static str {
        self.0
    }

    fn include_tests(&self) -> bool {
        true
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for call in cx.method_calls("unwrap") {
            out.report(call, "unwrap");
        }
    }
}

struct RawQuery;

impl Plugin for RawQuery {
    fn id(&self) -> &'static str {
        "raw-query"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for call in cx.calls("sqlx::query") {
            out.report(call, "use query_as, which checks the types");
        }
    }
}

/// Finds text from a request in SQL. The variants test the settings.
struct Sql(&'static str, fn(Taint) -> Taint);

impl Plugin for Sql {
    fn id(&self) -> &'static str {
        self.0
    }

    fn include_tests(&self) -> bool {
        self.0 == "sql-in-tests"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sql = Taint::new()
            .source(web_request_params())
            .sink(call("sqlx::query").arg(0))
            .cleaned_by(parse_to_number())
            .cleaned_by(call("escape"));
        for route in cx.taint((self.1)(sql)) {
            out.report_route(&route, "text from a request in SQL");
        }
    }
}

/// Only knows types and functions of the project it runs on.
struct OwnNames;

impl Plugin for OwnNames {
    fn id(&self) -> &'static str {
        "own-names"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sql = Taint::new()
            .source(input_of_type("crate::web::Signed"))
            .sink(call("crate::db::raw").arg(0))
            .trusted_check("crate::text::is_word");
        for route in cx.taint(sql) {
            out.report_route(&route, "text from a request in SQL");
        }
    }
}

/// Writes down each endpoint with what is around it, such as `GET /a [log, ?auth] login User`.
struct ListEndpoints;

impl Plugin for ListEndpoints {
    fn id(&self) -> &'static str {
        "list-endpoints"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for endpoint in cx.endpoints() {
            let sure = endpoint.layers().into_iter();
            let maybe = endpoint.possible_layers().into_iter();
            let layers: Vec<String> = sure
                .map(|layer| layer.text().to_owned())
                .chain(maybe.map(|layer| format!("?{}", layer.text())))
                .collect();
            let mut text = endpoint.to_string();
            if !layers.is_empty() {
                text += &format!(" [{}]", layers.join(", "));
            }
            for (is_so, word) in [
                (endpoint.is_behind("crate::login"), " login"),
                (endpoint.has_input("crate::User"), " User"),
                (!endpoint.is_served(), " unserved"),
            ] {
                text += if is_so { word } else { "" };
            }
            out.report(endpoint.code(), text);
        }
    }
}

/// Asks each question about a name that nobody has.
struct AsksWrongNames;

impl Plugin for AsksWrongNames {
    fn id(&self) -> &'static str {
        "asks-wrong-names"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let endpoint = cx.endpoints()[0];
        let function = endpoint.handlers()[0];
        let input = function.params()[0];
        let is_call = |code: &Code| matches!(code.kind(), Kind::Call { .. });
        let call = function.inside().find(is_call).unwrap();
        let has_answers = [
            endpoint.is_behind("crate::is_behind"),
            endpoint.has_input("crate::has_input"),
            function.always_calls("crate::always_calls"),
            function.always_tries("crate::always_tries"),
            function.is_named("crate::is_named"),
            function.is_surely_named("crate::is_surely_named"),
            function.is_in("crate::is_in"),
            function.is_from("crate::is_from"),
            function.derives("crate::derives"),
            input.has_type("crate::has_type"),
            input.has_type_inside("crate::has_type_inside"),
            call.is_call_to("crate::is_call_to"),
            call.is_allowed_by("crate::is_allowed_by"),
            function.reaches("crate::reaches"),
            function.route_to("crate::route_to").is_some(),
        ];
        let found = [
            cx.calls("crate::calls"),
            cx.macros("crate::macros"),
            cx.uses_of("crate::uses_of"),
            cx.definitions_of("crate::definitions_of"),
            cx.impls_of("crate::impls_of"),
            cx.compared_with(input_of_type("crate::compared_with")),
        ];
        if has_answers.contains(&true) || !found.concat().is_empty() {
            out.report(function, "nobody has these names");
        }
    }
}

/// What a function with `#[get(..)]` gets must not end up in a page.
struct Handlers(&'static str);

impl Plugin for Handlers {
    fn id(&self) -> &'static str {
        self.0
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let handlers = cx.find(|code| code.attributes().iter().any(|a| a.is_named("get")));
        let pages = Taint::new()
            .source(inputs_of(handlers))
            .sink(field("crate::Page::html"));
        for route in cx.taint(pages) {
            out.report_route(&route, "text from outside in a page");
        }
    }
}

/// What a visitor sends goes into a call that does this.
struct Visitors(&'static str, Concept);

impl Plugin for Visitors {
    fn id(&self) -> &'static str {
        self.0
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let calls = Taint::new()
            .source(web_request_params())
            .sink(calls_that(self.1));
        for route in cx.taint(calls) {
            out.report_route(&route, "a visitor decides what this does");
        }
    }
}

/// Follows far more than a real rule, to measure how long that takes.
struct Busy(&'static str, fn(Taint) -> Taint);

impl Plugin for Busy {
    fn id(&self) -> &'static str {
        self.0
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let files = Taint::new()
            .source(input_of_type("String"))
            .source(input_of_type("Path"))
            .source(input_of_type("str"))
            .sink(call("std::fs::File::open").arg(0));
        for route in cx.taint((self.1)(files)) {
            out.report_route(&route, "a path that was passed in");
        }
    }
}

/// The built in rule, once it is trusted.
struct TrustedSql;

impl Plugin for TrustedSql {
    fn id(&self) -> &'static str {
        "sql-list"
    }

    fn trust(&self) -> Trust {
        Trust::Trusted
    }

    fn examples(&self) -> Vec<Example> {
        rules::SqlInjection.examples()
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        rules::SqlInjection.check_project(cx, out);
    }
}

/// Reports each place once, with every route that leads there.
struct OncePerPlace;

impl Plugin for OncePerPlace {
    fn id(&self) -> &'static str {
        "once-per-place"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sql = Taint::new()
            .source(web_request_params())
            .sink(call("sqlx::query").arg(0));
        let routes = cx.taint(sql);
        if let Some(first) = routes.first() {
            let finding = out.report(first.sink(), "a request is in this query");
            for route in &routes {
                finding.route(route);
            }
        }
    }
}

/// A rule with another ID, so that it can run next to the first one.
struct Renamed<P>(&'static str, P);

impl<P: Plugin> Plugin for Renamed<P> {
    fn id(&self) -> &'static str {
        self.0
    }

    fn limits(&self) -> Limits {
        self.1.limits()
    }

    fn trust(&self) -> Trust {
        self.1.trust()
    }

    fn examples(&self) -> Vec<Example> {
        self.1.examples()
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        self.1.check_project(cx, out);
    }
}

/// Follows calls, and asks a question about them.
struct ReachesBoom;

impl Plugin for ReachesBoom {
    fn id(&self) -> &'static str {
        "reaches-boom"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let functions = cx.files().flat_map(|file| file.functions());
        let starts = functions.filter(|function| function.name() == "start");
        for route in starts.filter_map(|start| start.route_to("crate::boom")) {
            out.report_route(&route, "this calls boom")
                .dismiss_if_yes("fine", "Is it fine?");
        }
    }
}

struct StripeInPayments;

impl Plugin for StripeInPayments {
    fn id(&self) -> &'static str {
        "stripe-in-payments"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for usage in cx.uses_of("stripe") {
            if !usage.file().starts_with("src/payments") {
                out.report(usage, "only payments may use Stripe");
            }
        }
    }
}

/// Puts whole files into its message.
struct TellingRecursion;

impl Plugin for TellingRecursion {
    fn id(&self) -> &'static str {
        "telling-recursion"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let files = cx.files().map(|file| file.code().text());
        let all = files.collect::<Vec<_>>().join(" ");
        for circle in cx.call_loops() {
            out.report(circle.first(), all.clone()).route(&circle);
        }
    }
}

/// Uses the tree directly.
struct ApprovedOrders;

impl Plugin for ApprovedOrders {
    fn id(&self) -> &'static str {
        "approved-orders"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let orders = cx.find(|code| {
            matches!(code.kind(), Kind::New { .. })
                && code.full_names().iter().any(|n| n.ends_with("::Order"))
        });
        for order in orders {
            if cx.path() != "src/order.rs" {
                out.report(order, "make an Order with Order::new");
            }
        }
    }
}

struct NoDropTable;

impl Plugin for NoDropTable {
    fn id(&self) -> &'static str {
        "no-drop-table"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for hit in cx.find_text("migrations/*.sql", "DROP TABLE") {
            out.report(hit, "migrations must not drop tables")
                .dismiss_if_yes("temporary", "Is the table in `matched` a temporary one?");
        }
    }
}

/// Crashes on some files.
struct Broken;

impl Plugin for Broken {
    fn id(&self) -> &'static str {
        "broken"
    }

    fn check_file(&self, cx: &FileCx, _out: &mut Findings) {
        assert!(!cx.path().contains("odd"), "I did not expect {}", cx.path());
    }
}

struct TooMuch;

impl Plugin for TooMuch {
    fn id(&self) -> &'static str {
        "too-much"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for _ in 0..1_200 {
            out.report(cx.code(), "again");
        }
    }
}

/// Asks if an unwrap in a handler is safe. The variants test the settings.
struct UnwrapInHandler {
    id: &'static str,
    limits: Limits,
    trust: Trust,
    examples: bool,
}

impl Plugin for UnwrapInHandler {
    fn id(&self) -> &'static str {
        self.id
    }

    fn limits(&self) -> Limits {
        self.limits
    }

    fn trust(&self) -> Trust {
        self.trust
    }

    fn examples(&self) -> Vec<Example> {
        let bug = Example::bug("guarded", "fn bad() { m.get(&k).unwrap(); }");
        let safe = Example::safe(
            "guarded",
            "fn good() { if m.contains_key(&k) { m.get(&k).unwrap(); } }",
        );
        let mut examples = vec![bug, safe];
        if self.id == "unwrap-with-helper" {
            let code = "fn fine(k: &dyn Key) { if k.is_known() { m.get(&k).unwrap(); } }
                trait Key { fn is_known(&self) -> bool; }";
            examples.push(Example::safe("guarded", code));
            // Nobody says where `lookup` comes from.
            let code = "fn fine_too(k: Key) { if is_in(&k) { m.get(&k).unwrap(); } }
                fn is_in(k: &Key) -> bool { lookup(k) }";
            examples.push(Example::safe("guarded", code));
        }
        match self.examples {
            true => examples
                .into_iter()
                .map(|example| example.in_file("src/handlers/user.rs"))
                .collect(),
            false => Vec::new(),
        }
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if !cx.path().starts_with("src/handlers") {
            return;
        }
        for call in cx.method_calls("unwrap") {
            let finding = out.report(call, "unwrap can crash while serving a request");
            finding.dismiss_if_yes(
                "guarded",
                "Does `function` make sure that the value in `matched` is present before \
                 unwrapping it, so that this unwrap can never panic?",
            );
            if self.id == "two-questions" {
                finding.dismiss_if_no("reachable", "Can a request reach this code?");
            }
        }
    }
}

struct HardCodedKey;

impl Plugin for HardCodedKey {
    fn id(&self) -> &'static str {
        "hard-coded-key"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for text in cx.find(|code| matches!(code.kind(), Kind::Literal(Literal::Text))) {
            out.report(text, format!("{} looks like a key", text.text()))
                .dismiss_if_no("real", "Is the string in `matched` a real key?");
        }
    }
}

/// Its examples do not fit what it does.
struct WrongExamples;

impl Plugin for WrongExamples {
    fn id(&self) -> &'static str {
        "wrong-examples"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for call in cx.method_calls("unwrap") {
            out.report(call, "unwrap")
                .dismiss_if_yes("guarded", "Is it fine?");
        }
    }

    fn examples(&self) -> Vec<Example> {
        vec![
            Example::bug("guarded", "fn nothing_to_report() {}"),
            Example::bug("gaurded", "fn wrong_name() { x.unwrap(); }"),
            Example::bug("guarded", "fn does_not_parse( { x.unwrap(); }"),
        ]
    }
}

/// Its example is only a bug for somebody who knows the library.
struct LibraryExample;

impl Plugin for LibraryExample {
    fn id(&self) -> &'static str {
        "library-example"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let calls = Taint::new()
            .source(web_request_params())
            .sink(calls_that(SPEND_MONEY));
        for route in cx.taint(calls) {
            out.report_route(&route, "a visitor spends money")
                .dismiss_if_yes("fine", "Is it fine?");
        }
    }

    fn examples(&self) -> Vec<Example> {
        let code = "async fn pay(Query(sum): Query<String>, client: billing::Client) {
            client.refund(&sum);
        }";
        vec![Example::bug("fine", code)]
    }
}

/// A rule with one bug as an example.
struct OneExample(&'static str, String);

impl Plugin for OneExample {
    fn id(&self) -> &'static str {
        self.0
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for call in cx.method_calls("unwrap") {
            out.report(call, "unwrap")
                .dismiss_if_yes("fine", "Is it fine?");
        }
    }

    fn examples(&self) -> Vec<Example> {
        vec![Example::bug("fine", self.1.clone().leak())]
    }
}
