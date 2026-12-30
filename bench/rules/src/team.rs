//! Rules that a team with a web shop could have. No bug of the benchmark needs them. They show
//! that a rule about your own code is short, and they use the SDK the way that you would.
//!
//! The tests in `tests/team.rs` have code that breaks each rule, and code that keeps it.

use zeroday::plugins;
use zeroday::sdk::{
    Code, ExitKind, Findings, HttpMethod, Kind, Plugin, ProjectCx, Taint, any_of, call,
    input_of_type, value_of, web_request_params,
};

/// All of them.
pub fn team() -> Vec<Box<dyn Plugin>> {
    plugins![
        AskBeforeDelete,
        NoWaitWithLock,
        KeepAsyncFast,
        RunsOnWindows,
        NeedsLogin,
        OnlyTheOwner,
        SmallPages,
        ExplainTheApi,
    ]
}

/// Nobody deletes something without the permission for it, and the log says who did it.
struct AskBeforeDelete;

impl Plugin for AskBeforeDelete {
    fn id(&self) -> &'static str {
        "ask-before-delete"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for delete in cx.calls("crate::store::delete") {
            // Only to call it is not enough. It also has to say yes.
            let is_allowed = delete.conditions().into_iter().any(|one| {
                // After `if let Err(error) = may_delete(user) { return; }`, that does not fit.
                let says_yes = one.is != one.code.text().contains("Err(");
                says_yes && one.about.always_calls("crate::auth::may_delete")
            });
            if !is_allowed {
                out.report(delete, "call auth::may_delete before this");
            }
            for exit in delete.exits_without(|code| code.always_calls("crate::audit::write")) {
                if matches!(exit.kind, ExitKind::End | ExitKind::Return) {
                    out.report(
                        exit.code,
                        "call audit::write, because this deleted something",
                    );
                }
            }
        }
    }
}

/// Others may need the lock to go on, and then nobody ever does.
struct NoWaitWithLock;

impl Plugin for NoWaitWithLock {
    fn id(&self) -> &'static str {
        "no-wait-with-lock"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        // The lock of tokio can be held for longer.
        let is_std = |lock: &Code| {
            lock.receiver()
                .is_some_and(|x| x.has_type("std::sync::Mutex"))
        };
        let mut locks = cx.method_calls("lock");
        locks.retain(is_std);
        // Your own function can give a lock too.
        let gives_lock = |code: &Code| code.result().is_some_and(|ty| ty.name() == "MutexGuard");
        let functions = cx.functions().into_iter().filter(gives_lock);
        locks.extend(functions.flat_map(|function| cx.sure_callers(function)));
        for lock in locks {
            for wait in lock.code_while_alive().into_iter().filter(waits) {
                out.report(wait, "give the lock back before you wait");
            }
        }
    }
}

/// Whether others can run in between.
fn waits(code: &Code) -> bool {
    let macros = ["tokio::join", "tokio::select", "tokio::try_join"];
    matches!(code.kind(), Kind::Await { .. }) || macros.iter().any(|name| code.is_call_to(name))
}

/// What takes long in async code stops everybody else on the same thread.
struct KeepAsyncFast;

impl Plugin for KeepAsyncFast {
    fn id(&self) -> &'static str {
        "keep-async-fast"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let others = ["spawn_blocking", "block_in_place", "std::thread::spawn"];
        let walk = cx
            .walk()
            .stop_at(|code| others.iter().any(|name| code.is_call_to(name)));
        let is_slow = |code: Code| {
            matches!(code.kind(), Kind::Call { .. })
                && (code.is_from("std::fs") || code.is_named("std::thread::sleep"))
        };
        for slow in cx.find(is_slow) {
            for route in walk.up_from(slow, starts_async) {
                out.report_route(&route, "do this in spawn_blocking, or with tokio::fs");
            }
        }
    }
}

/// An `async fn`, or an `async` block that is not in one.
fn starts_async(code: Code) -> bool {
    let is_in_other = || code.function().is_some_and(|function| function.is_async());
    match code.kind() {
        Kind::Function { .. } => code.is_async(),
        Kind::Async { .. } => !is_in_other(),
        _ => false,
    }
}

/// Our own computers all run Linux, so nobody notices what does not build on Windows.
struct RunsOnWindows;

impl Plugin for RunsOnWindows {
    fn id(&self) -> &'static str {
        "runs-on-windows"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let windows = |name: &str, value: Option<&str>| match name {
            "windows" => Some(true),
            "unix" => Some(false),
            "target_os" | "target_family" => Some(value == Some("windows")),
            _ => None,
        };
        for unix in cx.uses_of("std::os::unix") {
            if unix.is_built(windows) != Some(false) {
                out.report(
                    unix,
                    "Windows has no std::os::unix, so put #[cfg(unix)] around it",
                );
            }
        }
    }
}

/// Everything that changes something is for users who are logged in.
struct NeedsLogin;

impl Plugin for NeedsLogin {
    fn id(&self) -> &'static str {
        "needs-login"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        // The login itself cannot need one.
        let open = [(HttpMethod::Post, "/login")];
        for endpoint in cx.endpoints() {
            let has_login = endpoint.has_input("crate::auth::User")
                || endpoint.is_behind("crate::auth::require_login");
            let address = (endpoint.method(), endpoint.path());
            if has_login || endpoint.method().only_reads() || open.contains(&address) {
                continue;
            }
            let mut maybe = endpoint.possible_layers().into_iter();
            let message = match maybe.any(|layer| layer.text().contains("require_login")) {
                true => format!("{endpoint} does not always have the login around it"),
                false => format!("anybody can call {endpoint}"),
            };
            out.report(endpoint.code(), message);
        }
    }
}

/// An order has the address of somebody, so only its owner gets to see it.
struct OnlyTheOwner;

impl Plugin for OnlyTheOwner {
    fn id(&self) -> &'static str {
        "only-the-owner"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let owner_checks = cx.compared_with(input_of_type("crate::auth::User"));
        let orders = Taint::new()
            .source(call("crate::store::find_order"))
            .sink(call("crate::page::show_order").arg(0))
            .trusted_check_of_part(any_of(owner_checks));
        for route in cx.taint(orders) {
            out.report_route(&route, "compare the owner of the order with the user");
        }
    }
}

/// Whoever asks for a million rows gets them, and then the shop is down.
struct SmallPages;

impl Plugin for SmallPages {
    fn id(&self) -> &'static str {
        "small-pages"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let sizes = Taint::new()
            .source(web_request_params())
            .sink(call("crate::store::list_orders").arg(0))
            .cleaned_by(value_of(cx.limited_numbers()));
        for route in cx.taint(sizes) {
            out.report_route(&route, "give the number of rows a maximum");
        }
    }
}

/// Other teams use our library, and they only see its docs.
struct ExplainTheApi;

impl Plugin for ExplainTheApi {
    fn id(&self) -> &'static str {
        "explain-the-api"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for function in cx.functions().into_iter().filter(is_ours) {
            let can_fail = function.result().is_some_and(|ty| ty.name() == "Result");
            if can_fail && !function.docs().contains("# Errors") {
                out.report(function, "say under `# Errors` when this fails");
            }
            let attributes = function.attributes().into_iter();
            for old in attributes.filter(|one| one.name() == "deprecated") {
                let note = function
                    .attribute_value("deprecated", "note")
                    .or(old.arg(0));
                let texts = note.map(Code::possible_texts).unwrap_or_default();
                if !texts.iter().any(|text| text.contains("use ")) {
                    out.report(function, "say in the note what to use instead");
                }
            }
        }
    }
}

/// Whether others can call this, and we decided how. A trait says what its functions do.
fn is_ours(function: &Code) -> bool {
    let is_for_trait = |code: Code| {
        matches!(
            code.kind(),
            Kind::Impl {
                interface: Some(_),
                ..
            }
        )
    };
    function.is_exported() && !function.parent().is_some_and(is_for_trait)
}
