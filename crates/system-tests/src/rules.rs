use zeroday::sdk::{FileCx, Findings, Kind, Plugin, ProjectCx};
use zeroday::{plugins, rules};

pub fn all() -> Vec<Box<dyn Plugin>> {
    plugins![
        rules::Unwrap,
        UnwrapInTests,
        RawQuery,
        StripeInPayments,
        Layers,
        HandlerNames,
        NoRecursion,
        CheckPermission,
        ApprovedOrders,
        NoDropTable,
        Broken,
        TooMuch,
    ]
}

/// Like the built in rule, but it also wants to see tests.
struct UnwrapInTests;

impl Plugin for UnwrapInTests {
    fn id(&self) -> &'static str {
        "unwrap-in-tests"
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

struct Layers;

impl Plugin for Layers {
    fn id(&self) -> &'static str {
        "layers"
    }

    fn why(&self) -> Option<&'static str> {
        Some("docs/decisions/007-layers.md")
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if cx.path().starts_with("src/handlers") {
            for usage in cx.uses_of("crate::db") {
                out.report(usage, "handlers must go through a service");
            }
        }
    }
}

struct HandlerNames;

impl Plugin for HandlerNames {
    fn id(&self) -> &'static str {
        "handler-names"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for item in cx.types() {
            if cx.path().starts_with("src/handlers") && !item.name().ends_with("Handler") {
                out.report(item, "types in src/handlers must end with Handler");
            }
        }
    }
}

struct NoRecursion;

impl Plugin for NoRecursion {
    fn id(&self) -> &'static str {
        "no-recursion"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        for circle in cx.call_loops() {
            out.report(circle.first(), "recursion is not allowed, use a loop")
                .route(&circle);
        }
    }
}

struct CheckPermission;

impl Plugin for CheckPermission {
    fn id(&self) -> &'static str {
        "check-permission"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        for function in cx.functions() {
            if cx.path().starts_with("src/handlers") && !cx.reaches(function, "check_permission") {
                out.report(function, "every handler has to check the permission");
            }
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
