//! Rules for the example shop, written like those of a user.

use zeroday::plugins;
use zeroday::sdk::{Code, Exit, FileCx, Findings, Kind, Plugin, ProjectCx, on_windows};

pub fn all() -> Vec<Box<dyn Plugin>> {
    plugins![
        DeleteNeedsCheck,
        ChangeNeedsLogin,
        DeleteNeedsWhere,
        TransactionNeedsAnEnd,
        NoAwaitWithLock,
        BuildsOnWindows,
        NoLongWait,
        CommitNeedsANote,
        RemoveTheLabel,
        LookAtTheVoucher,
    ]
}

/// The check can also be in a helper.
struct DeleteNeedsCheck;

impl Plugin for DeleteNeedsCheck {
    fn id(&self) -> &'static str {
        "delete-needs-check"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for delete in cx.calls("crate::db::Shop::delete_order") {
            if !delete.is_allowed_by("crate::auth::may_change") {
                out.report(delete, "ask may_change first");
            }
        }
    }
}

struct ChangeNeedsLogin;

impl Plugin for ChangeNeedsLogin {
    fn id(&self) -> &'static str {
        "change-needs-login"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for endpoint in cx.endpoints() {
            let has_login = endpoint.has_input("crate::auth::User")
                || endpoint.is_behind("crate::auth::require_admin");
            if !endpoint.method().only_reads() && !has_login {
                out.report(endpoint.code(), format!("anybody can call {endpoint}"));
            }
        }
    }
}

/// Reads the text of the query, also if it is put together.
struct DeleteNeedsWhere;

impl Plugin for DeleteNeedsWhere {
    fn id(&self) -> &'static str {
        "delete-needs-where"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for query in cx.calls("sqlx::query") {
            let texts = query
                .args()
                .first()
                .map_or(Vec::new(), |sql| sql.possible_texts());
            let is_bad = |sql: &String| sql.starts_with("DELETE") && !sql.contains("WHERE");
            if let Some(sql) = texts.into_iter().find(is_bad) {
                out.report(query, format!("this can delete everything: {sql}"));
            }
        }
    }
}

/// Without `commit` or `rollback`, nobody knows whether that was on purpose.
struct TransactionNeedsAnEnd;

impl Plugin for TransactionNeedsAnEnd {
    fn id(&self) -> &'static str {
        "transaction-needs-an-end"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let is_end = |code: Code| {
            matches!(code.kind(), Kind::MethodCall { .. })
                && matches!(code.name(), "commit" | "rollback")
        };
        for start in cx.method_calls("begin") {
            // Only if there is a transaction. A handler can still refuse after that.
            let mut exits = start.if_it_says(true).exits_without(is_end);
            exits.retain(|exit| !exit.is_error());
            if let Some(exit) = exits.first() {
                let line = exit.code.line();
                out.report(start, format!("line {line} leaves it open"));
            }
        }
    }
}

struct NoAwaitWithLock;

impl Plugin for NoAwaitWithLock {
    fn id(&self) -> &'static str {
        "no-await-with-lock"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for lock in cx.method_calls("lock") {
            let held = lock.code_while_alive().into_iter();
            let mut waits = held.filter(|code| code.is_await());
            if let Some(wait) = waits.next() {
                let line = wait.line();
                out.report(lock, format!("others have to wait for line {line}"));
            }
        }
    }
}

struct BuildsOnWindows;

impl Plugin for BuildsOnWindows {
    fn id(&self) -> &'static str {
        "builds-on-windows"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for usage in cx.uses_of("std::os::unix") {
            if usage.is_built(on_windows) != Some(false) {
                out.report(usage, "Windows does not have this");
            }
        }
    }
}

/// Looks up where the time comes from. A constant can have another value with some feature.
struct NoLongWait;

impl Plugin for NoLongWait {
    fn id(&self) -> &'static str {
        "no-long-wait"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for timeout in cx.method_calls("timeout") {
            let Some(mut wait) = timeout.arg(0).map(Code::unwrapped) else {
                continue;
            };
            while let Some(from) = wait.made_from() {
                wait = from.unwrapped();
            }
            if !wait.is_call_to("std::time::Duration::from_secs") {
                continue;
            }
            let seconds = wait.arg(0).map_or(Vec::new(), Code::possible_numbers);
            let most = seconds.into_iter().flatten().max().unwrap_or(0);
            if most > 30 {
                out.report(timeout, format!("a visitor may wait {most} seconds"));
            }
        }
    }
}

/// A label has an address on it, so it cannot stay on the disk. It is enough to try, because nobody
/// can do more if that fails.
struct RemoveTheLabel;

impl Plugin for RemoveTheLabel {
    fn id(&self) -> &'static str {
        "remove-the-label"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let removes = |code: Code| code.always_tries("std::fs::remove_file");
        for save in cx.calls("crate::labels::save") {
            let exits = save.if_it_says(true).exits_without(removes);
            if let Some(exit) = exits.first() {
                let line = exit.code.line();
                out.report(save, format!("line {line} leaves it on the disk"));
            }
        }
    }
}

/// A wrong voucher has to stop somebody. If zeroday does not know what happens to the answer, this
/// says nothing.
struct LookAtTheVoucher;

impl Plugin for LookAtTheVoucher {
    fn id(&self) -> &'static str {
        "look-at-the-voucher"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for check in cx.calls("crate::vouchers::check") {
            let no = check.if_it_says(false);
            let exits = no.exits_without(|code| code == check);
            if no.is_known() && exits.iter().any(Exit::ends_well) {
                out.report(check, "this goes on with a wrong voucher");
            }
        }
    }
}

/// A helper can also write the note. If that fails and nobody looks, there is none, so this is
/// `always_calls` and not `always_tries`.
struct CommitNeedsANote;

impl Plugin for CommitNeedsANote {
    fn id(&self) -> &'static str {
        "commit-needs-a-note"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        let is_note = |code: Code| code.always_calls("crate::db::note_change");
        for commit in cx.method_calls("commit") {
            if !commit.is_always_after(is_note) {
                out.report(commit, "nobody will know who changed this");
            }
        }
    }
}
