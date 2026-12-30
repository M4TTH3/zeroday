use std::collections::{BTreeSet, HashMap, HashSet};

use zeroday_sdk::{Code, Example, Findings, Kind, Literal, Plugin, ProjectCx, words};

/// Reports a check that keeps requests out of your own network, but forgets some
/// addresses. A visitor can use those to make the server talk to machines that only it can
/// reach. `0.0.0.0` leads to your own machine, and `169.254.169.254` gives out passwords in
/// many clouds.
///
/// To fix it, add what the message lists. Call `to_canonical` first, because
/// `::ffff:127.0.0.1` is an IPv6 address that leads to `127.0.0.1`. Check the address that
/// the server really connects to, and not only the name in a URL.
///
/// It looks at functions that know private addresses and `127.0.0.1`, together with the
/// functions that they call and those that lead to them in up to three calls. To be quiet,
/// it leaves out a check if no name around it hints at a request, such as `Url` or
/// `is_blocked`. It does not notice if a check only forgets `172.16.0.0/12`, or if it never
/// mentions private addresses.
pub struct IncompleteAddressCheck;

const LETS_IN: &str = "Is the check in `matched` fine for what `function` uses it for? It is if \
                       `function` only trusts, describes or picks the private addresses, for \
                       example to show one, to choose `http`, or to know that a visitor is in the \
                       same network. It is also fine if other checks in `function` refuse all the \
                       other addresses that are not public, or if only addresses from a list are \
                       allowed. It is not fine if `function` wants to refuse private addresses and \
                       link-local ones, `0.0.0.0` or IPv6 ones that stand for IPv4 can still get \
                       through.";

/// Addresses that lead into the own network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Own {
    Loopback4,
    Private,
    LinkLocal4,
    Unspecified4,
    Loopback6,
    Unspecified6,
    UniqueLocal,
    LinkLocal6,
    /// An IPv4 address inside an IPv6 one.
    Mapped,
}

use Own::*;

const IPV4: [Own; 4] = [Loopback4, Private, LinkLocal4, Unspecified4];
const IPV6: [Own; 5] = [Loopback6, Unspecified6, UniqueLocal, LinkLocal6, Mapped];

impl Own {
    fn text(self) -> &'static str {
        match self {
            Loopback4 => "`127.0.0.0/8`",
            Private => "`10.0.0.0/8`",
            LinkLocal4 => "`169.254.0.0/16`",
            Unspecified4 => "`0.0.0.0`",
            Loopback6 => "`::1`",
            Unspecified6 => "`::`",
            UniqueLocal => "`fc00::/7`",
            LinkLocal6 => "`fe80::/10`",
            Mapped => "`::ffff:127.0.0.1`",
        }
    }
}

/// Methods of an address that show that a function looks at what kind it is.
const LOOKS: &[&str] = &[
    "is_link_local",
    "is_loopback",
    "is_private",
    "is_unicast_link_local",
    "is_unique_local",
    "is_unspecified",
    "octets",
    "segments",
    "to_bits",
    "to_canonical",
    "to_ipv4",
    "to_ipv4_mapped",
];

/// Names of functions, methods and types that send a request or look up a host.
const ASKS: &[&str] = &[
    "Uri",
    "Url",
    "connect",
    "domain",
    "host_str",
    "lookup_host",
    "lookup_ip",
    "redirect",
    "resolve",
    "to_socket_addrs",
];

/// Words in the name of a function that keeps something out.
const KEEPS_OUT: &[&str] = &[
    "allow", "block", "denied", "deny", "disallow", "fetch", "forbid", "global", "guard",
    "invalid", "internal", "permit", "prohibit", "public", "reject", "restrict", "safe", "ssrf",
    "unsafe", "valid", "webhook",
];

/// Words in the name of a function that is true for an address that is fine.
const LETS_THROUGH: &[&str] = &[
    "allow", "extern", "global", "ok", "permit", "public", "routable", "safe", "valid",
];

/// What one function does itself.
#[derive(Default)]
struct Function<'a> {
    knows: BTreeSet<Own>,
    /// Where it looks at an address, for each version.
    at: [Option<Code<'a>>; 2],
    /// Whether it can get an IPv6 address.
    gets_ipv6: bool,
    is_about_requests: bool,
}

/// The functions that look at addresses, and those around them.
struct Checks<'a> {
    functions: HashMap<Code<'a>, Function<'a>>,
    callers: HashMap<Code<'a>, Vec<Code<'a>>>,
    callees: HashMap<Code<'a>, Vec<Code<'a>>>,
}

impl<'a> Checks<'a> {
    fn new(cx: &ProjectCx<'a>) -> Self {
        let mut constants: HashMap<&str, Vec<Code>> = HashMap::new();
        for code in cx.find(|code| matches!(code.kind(), Kind::Global { .. })) {
            constants.entry(code.name()).or_default().push(code);
        }
        let is_list = |code: Code| match code.kind() {
            Kind::Literal(Literal::Text) => code.text().contains("192.168."),
            Kind::Literal(Literal::Number) => code.text().to_lowercase().starts_with("0xc0a8"),
            Kind::Call { .. } => code.text().contains("(192, 168, "),
            _ => false,
        };
        let mut lists = constants.clone();
        lists.retain(|_, all| all.iter().any(|constant| constant.inside().any(is_list)));
        let looks = cx.find(|code| match code.kind() {
            Kind::MethodCall { .. } => LOOKS.contains(&code.name()),
            Kind::Path { .. } => lists.contains_key(code.name()),
            _ => is_list(code),
        });
        let function = |code: Code<'a>| code.function().filter(|f| !f.is_test());
        let mut all = HashSet::new();
        let mut last: Vec<_> = looks.into_iter().filter_map(function).collect();
        last.retain(|&function| all.insert(function));
        let (mut callers, mut callees) = (HashMap::new(), HashMap::new());
        for _ in 0..3 {
            let mut next = Vec::new();
            for callee in last {
                let calls = cx.sure_callers(callee).into_iter().filter_map(function);
                for caller in calls.filter(|&caller| caller != callee) {
                    callers.entry(callee).or_insert_with(Vec::new).push(caller);
                    callees.entry(caller).or_insert_with(Vec::new).push(callee);
                    next.push(caller);
                }
            }
            next.retain(|&function| all.insert(function));
            last = next;
        }
        let read = |&function: &Code<'a>| (function, Function::read(function, &constants));
        Checks {
            functions: all.iter().map(read).collect(),
            callers,
            callees,
        }
    }

    /// Everything that can be reached over `next`, with the start.
    fn reach(start: Code<'a>, next: &HashMap<Code<'a>, Vec<Code<'a>>>) -> Vec<Code<'a>> {
        let mut found = vec![start];
        let mut seen = HashSet::from([start]);
        let mut at = 0;
        while let Some(function) = found.get(at) {
            let others = next.get(function).into_iter().flatten();
            found.extend(others.filter(|&&other| seen.insert(other)));
            at += 1;
        }
        found
    }

    /// Whether a function and all that it calls know private addresses and `127.0.0.1`.
    fn is_check(&self, function: Code<'a>) -> bool {
        let all = Self::reach(function, &self.callees);
        let knows = |own: Own| all.iter().any(|f| self.functions[f].knows.contains(&own));
        knows(Private) && (knows(Loopback4) || knows(Loopback6))
    }

    /// What belongs to the check in a function, from the functions around it and what those
    /// call. If one of them only calls something else that leads to one of the `checks`, that
    /// is another check.
    fn whole(
        &self,
        function: Code<'a>,
        around: &[Code<'a>],
        checks: &HashSet<Code<'a>>,
    ) -> Vec<Code<'a>> {
        let mut whole = Self::reach(function, &self.callees);
        let mut seen: HashSet<_> = whole.iter().copied().collect();
        for caller in around {
            whole.extend(seen.insert(*caller).then_some(*caller));
            for &callee in self.callees.get(caller).into_iter().flatten() {
                let is_other = checks.contains(&callee) && self.functions[&callee].knows.is_empty();
                if !is_other && !seen.contains(&callee) {
                    let called = Self::reach(callee, &self.callees).into_iter();
                    whole.extend(called.filter(|&f| seen.insert(f)));
                }
            }
        }
        whole
    }
}

impl Plugin for IncompleteAddressCheck {
    fn id(&self) -> &'static str {
        "incomplete-address-check"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let checks = Checks::new(cx);
        let mut found: Vec<_> = checks.functions.keys().copied().collect();
        found.retain(|&function| checks.is_check(function));
        found.sort_by_key(|function| (function.file(), function.line()));
        let is_check: HashSet<_> = found.iter().copied().collect();
        // The smallest function that has the whole check. If two call each other, both count.
        found.retain(|&function| {
            let called = Checks::reach(function, &checks.callees);
            let callers: HashSet<_> = Checks::reach(function, &checks.callers)
                .into_iter()
                .collect();
            let is_smaller = |other| is_check.contains(other) && !callers.contains(other);
            !called.iter().any(is_smaller)
        });
        let mut done = HashSet::new();
        for function in found {
            if done.contains(&function) {
                continue;
            }
            let around = Checks::reach(function, &checks.callers);
            let whole = checks.whole(function, &around, &is_check);
            done.extend(whole.iter().copied());
            let whole: Vec<_> = whole.iter().map(|f| &checks.functions[f]).collect();
            if !whole.iter().any(|f| f.is_about_requests) {
                continue;
            }
            let knows: BTreeSet<_> = whole.iter().flat_map(|f| &f.knows).copied().collect();
            let gets_ipv6 = whole.iter().any(|f| f.gets_ipv6);
            let is_missing = |own: &Own| !knows.contains(own);
            let missing4: Vec<_> = IPV4.into_iter().filter(is_missing).collect();
            let mut missing6: Vec<_> = IPV6.into_iter().filter(is_missing).collect();
            if !gets_ipv6 {
                missing6.clear();
            }
            let mut texts: Vec<_> = missing4.iter().map(|own| own.text()).collect();
            match missing6.len() == IPV6.len() {
                true => texts.push("all of IPv6"),
                false => texts.extend(missing6.iter().map(|own| own.text())),
            }
            let Some(last) = texts.pop() else {
                continue;
            };
            let forgets = match texts.is_empty() {
                true => last.to_owned(),
                false => format!("{} and {last}", texts.join(", ")),
            };
            let [at4, at6] = checks.functions[&function].at;
            let other6 = || whole.iter().find_map(|f| f.at[1]);
            let at = match missing4.is_empty() {
                true => at6.or_else(other6).or(at4),
                false => at4.or(at6),
            };
            let message =
                format!("this check keeps requests out of your own network, but forgets {forgets}");
            let finding = out.report(at.unwrap_or(function), message);
            let top = around[1..].iter().rev();
            // With its full name, because others can have a method called the same.
            let names = function.full_names();
            let name = names.first().map_or(function.name(), String::as_str);
            let mut routes = top.filter_map(|&f| cx.route_to(f, name));
            if let Some(route) = routes.next() {
                finding.route(&route);
            }
            finding.dismiss_if_yes("lets_in", LETS_IN);
        }
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("lets_in", code);
    vec![
        bug(r#"
async fn preview(url: Url, client: &Client) -> Result<String, Error> {
    let host = url.host_str().ok_or(Error::BadUrl)?;
    for addr in lookup_host((host, 443)).await? {
        if is_internal(addr.ip()) { return Err(Error::BadUrl); }
    }
    Ok(client.get(url).send().await?.text().await?)
}
fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback(),
    }
}"#),
        // It says what is fine, and not what is bad.
        bug(r#"
fn check_hook(url: &Url) -> Result<(), Error> {
    let fine = match url.host() {
        Some(Host::Ipv4(ip)) => !ip.is_loopback() && !ip.is_private() && !ip.is_link_local(),
        Some(Host::Ipv6(ip)) => !ip.is_loopback() && !ip.is_unique_local(),
        Some(Host::Domain(name)) => name != "localhost",
        None => false,
    };
    fine.then_some(()).ok_or(Error::BadHook)
}"#),
        // The word trusted is about the website, and not about the private address.
        bug(r#"
async fn fetch_trusted(url: Url, client: &Client) -> Result<Bytes, Error> {
    let ip = resolve(&url).await?;
    let IpAddr::V4(v4) = ip else { return Ok(client.get(url).send().await?.bytes().await?) };
    if v4.is_private() || v4.is_loopback() || v4.is_link_local() {
        warn!("{url} leads to the private address {v4}");
        return Err(Error::Private);
    }
    Ok(client.get(url).send().await?.bytes().await?)
}"#),
        // Leaves private addresses out of a list, and connects to the others.
        bug(r#"
async fn resolve_public(name: &str) -> Result<Vec<SocketAddr>, Error> {
    let all = lookup_host((name, 443)).await?;
    let is_private = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_unspecified(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified(),
    };
    Ok(all.filter(|addr| !is_private(addr.ip())).collect())
}"#),
        bug(r#"
fn is_forbidden(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else { return false };
    let [a, b, ..] = ip.octets();
    a == 10 || a == 127 || (a == 172 && (16..32).contains(&b)) || (a == 192 && b == 168)
}
fn redirect_policy() -> Policy {
    Policy::custom(|attempt| match attempt.url().host() {
        Some(Host::Ipv4(ip)) if is_forbidden(ip.into()) => attempt.stop(),
        Some(Host::Ipv6(ip)) if is_forbidden(ip.into()) => attempt.stop(),
        _ => attempt.follow(),
    })
}"#),
        // Administrators may do it, everybody else may not.
        bug(r#"
fn validate_target(user: &User, addr: SocketAddr) -> Result<(), Error> {
    if user.is_admin { return Ok(()); }
    let is_own = match addr.ip() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unicast_link_local(),
    };
    if is_own { Err(Error::Forbidden) } else { Ok(()) }
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("lets_in", code);
    vec![
        safe(
            r#"
fn needs_login(visitor: IpAddr, url: &Url) -> bool {
    let is_home = match visitor {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback(),
    };
    !is_home || url.path().starts_with("/admin")
}"#,
        ),
        safe(
            r#"
fn print_public_url(port: u16, addresses: &[IpAddr]) {
    for ip in addresses {
        let place = match ip {
            IpAddr::V4(ip) if ip.is_loopback() => "on this computer",
            IpAddr::V4(ip) if ip.is_private() => "in your network",
            _ => "from everywhere",
        };
        println!("open http://{ip}:{port} {place}");
    }
}"#,
        ),
        safe(
            r#"
fn default_scheme(url: &Url) -> &'static str {
    match url.host() {
        Some(Host::Ipv4(ip)) if ip.is_loopback() || ip.is_private() => "http",
        Some(Host::Ipv6(ip)) if ip.is_loopback() => "http",
        _ => "https",
    }
}"#,
        ),
        // The address to show to others in the same network.
        safe(
            r#"
fn internal_address(interfaces: &[Interface]) -> Option<IpAddr> {
    let mut all = interfaces.iter().map(|interface| interface.ip);
    all.find(|ip| match ip {
        IpAddr::V4(ip) => ip.is_private() && !ip.is_loopback(),
        IpAddr::V6(_) => false,
    })
}"#,
        ),
        safe(
            r#"
fn real_visitor(peer: IpAddr, headers: &HeaderMap) -> Result<IpAddr, Error> {
    if !is_internal(peer) { return Ok(peer); }
    let header = headers.get("x-forwarded-for").ok_or(Error::NoHeader)?;
    Ok(header.to_str()?.parse()?)
}
fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}"#,
        ),
    ]
}

impl<'a> Function<'a> {
    fn read(function: Code<'a>, constants: &HashMap<&str, Vec<Code<'a>>>) -> Self {
        let mut this = Function {
            is_about_requests: has_word(function.name(), KEEPS_OUT),
            ..Function::default()
        };
        let mut numbers = HashSet::new();
        for code in function.inside() {
            this.look(code, &mut numbers);
            // Lists such as `const PRIVATE: [&str; 3]`.
            let is_path = matches!(code.kind(), Kind::Path { .. });
            for constant in constants.get(code.name()).into_iter().flatten() {
                if is_path {
                    constant
                        .inside()
                        .for_each(|code| this.look(code, &mut numbers));
                }
            }
        }
        this.look_at_numbers(&numbers);
        this
    }

    fn look(&mut self, code: Code<'a>, numbers: &mut HashSet<String>) {
        let name = code.name();
        self.is_about_requests |= ASKS.contains(&name);
        self.gets_ipv6 |= ["IpAddr", "Ipv6Addr", "SocketAddr", "V6", "Ipv6"].contains(&name);
        self.gets_ipv6 |= ["lookup_host", "to_socket_addrs"].contains(&name);
        match code.kind() {
            // Your own method with this name is one of the functions.
            Kind::MethodCall { .. } if code.sure_targets().is_empty() && is_of_address(code) => {
                let [is_4, is_6] = versions(code);
                let mut add = |own: Own| {
                    self.knows.insert(own);
                    let place = &mut self.at[usize::from(own > Unspecified4)];
                    *place = place.or(Some(code));
                };
                match name {
                    "is_private" => add(Private),
                    "is_link_local" => add(LinkLocal4),
                    "is_unique_local" => add(UniqueLocal),
                    "is_unicast_link_local" | "is_unicast_link_local_strict" => add(LinkLocal6),
                    "is_ipv4_mapped" | "to_canonical" | "to_ipv4" | "to_ipv4_mapped" => add(Mapped),
                    "is_global" => [IPV4.as_slice(), &IPV6].concat().into_iter().for_each(add),
                    "is_loopback" | "is_unspecified" => {
                        let (own4, own6) = match name {
                            "is_loopback" => (Loopback4, Loopback6),
                            _ => (Unspecified4, Unspecified6),
                        };
                        is_4.then(|| add(own4));
                        is_6.then(|| add(own6));
                    }
                    _ => {}
                }
            }
            Kind::Path { segments, .. } if segments.len() > 1 && is_compared(code) => {
                let is_6 = code.text().contains("Ipv6Addr");
                match (name, is_6) {
                    ("LOCALHOST", false) => self.knows.insert(Loopback4),
                    ("LOCALHOST", true) => self.knows.insert(Loopback6),
                    ("UNSPECIFIED", false) => self.knows.insert(Unspecified4),
                    ("UNSPECIFIED", true) => self.knows.insert(Unspecified6),
                    _ => false,
                };
            }
            _ if refuses_ipv6(code) => self.knows.extend(IPV6),
            // `127.0.0.0/8` is always a network, but `127.0.0.1` can be where a server listens.
            Kind::Literal(Literal::Text) if code.text().contains('/') || is_compared(code) => {
                self.look_at_text(code.quoted().unwrap_or_default());
            }
            Kind::Literal(Literal::Number) => {
                let number = code.text().to_lowercase().replace('_', "");
                let number = number.trim_end_matches("u8").trim_end_matches("u16");
                if number != "0" {
                    numbers.insert(number.to_owned());
                } else {
                    self.look_at_zero(code);
                }
            }
            _ => {}
        }
    }

    /// For `octets[0] == 0`, `[0, ..]` or `Ipv4Addr::new(0, 0, 0, 0)`.
    fn look_at_zero(&mut self, zero: Code<'a>) {
        let is_any_of = |code: &Code| matches!(code.kind(), Kind::AnyOf { .. });
        // All of `0 | 10 | 127`.
        let part = zero.around().take_while(is_any_of).last().unwrap_or(zero);
        let Some(parent) = part.parent() else {
            return;
        };
        let is_first =
            |parts: &Vec<_>| parts.first().is_some_and(|&first| parent.at(first) == part);
        let is_list = parent.text().starts_with('[');
        let parts = match parent.kind() {
            Kind::Pattern { parts, .. } if is_list => Some(parts),
            // Fewer numbers are something else, such as `[0, 1]`.
            Kind::List { items } if is_list && items.len() >= 4 => {
                is_compared(parent).then_some(items)
            }
            Kind::Call { callee, args } if parent.at(*callee).text().contains("Addr") => {
                is_compared(parent).then_some(args)
            }
            _ => None,
        };
        if let Some(parts) = parts {
            if let Some(&last) = parts.last().filter(|_| is_first(parts)) {
                self.look_at_parts(parent, parent.at(last), parts.len());
            }
            return;
        }
        let is_ipv4 = match parent.kind() {
            Kind::Binary { op, left, .. } => {
                ["==", "!="].contains(&parent.text_of(*op)) && is_first_octet(parent.at(*left))
            }
            // `match (a, b) { (0, _) => .. }`
            Kind::Pattern { path: None, parts } => is_first(parts) && matches_first_octet(parent),
            Kind::Arm { .. } => matches_first_octet(parent),
            _ => ["[0; 4]", "[0u8; 4]"].contains(&parent.text()) && is_compared(parent),
        };
        if is_ipv4 {
            self.knows.insert(Unspecified4);
        }
    }

    /// For an address with this many numbers, of which the first one is 0.
    fn look_at_parts(&mut self, address: Code<'a>, last: Code<'a>, count: usize) {
        if count <= 4 {
            self.knows.insert(Unspecified4);
        } else if address.text().to_lowercase().contains("0xff") {
            self.knows.insert(Mapped);
        } else {
            // The last one is `1`, or something like `0 | 1`.
            self.knows.extend((last.text() != "0").then_some(Loopback6));
            self.knows
                .extend((last.text() != "1").then_some(Unspecified6));
        }
    }

    fn look_at_text(&mut self, text: &str) {
        let text = text.trim_start_matches('[').to_lowercase();
        // `0.0.0.0/0` is everything.
        if text == "0.0.0.0/0" {
            return;
        }
        // With a port, as in `0.0.0.0:80`, a server listens there.
        if text.contains("]:") || text.contains('.') && !text.starts_with(':') && text.contains(':')
        {
            return;
        }
        for (start, own) in [
            ("127.", Loopback4),
            ("192.168.", Private),
            ("169.254.", LinkLocal4),
            ("0.0.0.0", Unspecified4),
            ("::1", Loopback6),
            ("fc00", UniqueLocal),
            ("fd", UniqueLocal),
            ("fe80", LinkLocal6),
            ("::ffff:", Mapped),
        ] {
            if text.starts_with(start) {
                self.knows.insert(own);
            }
        }
        // For `starts_with("0.")`.
        if text == "0." {
            self.knows.insert(Unspecified4);
        }
        if ["::", "::/128"].contains(&text.trim_end_matches(']')) {
            self.knows.insert(Unspecified6);
        }
    }

    /// `numbers` are all but 0, in lowercase.
    fn look_at_numbers(&mut self, numbers: &HashSet<String>) {
        let has = |all: &[&str]| all.iter().all(|&number| numbers.contains(number));
        // Also `0xa9fe0000`, for an address as one number.
        let starts = |start: &str| numbers.iter().any(|number| number.starts_with(start));
        for (is_there, own) in [
            (has(&["127"]) || starts("0x7f"), Loopback4),
            (
                has(&["192", "168"]) || has(&["0xc0", "0xa8"]) || starts("0xc0a8"),
                Private,
            ),
            (
                has(&["169", "254"]) || has(&["0xa9", "0xfe"]) || starts("0xa9fe"),
                LinkLocal4,
            ),
            (
                has(&["0xfc"]) || has(&["0xfd"]) || starts("0xfc00"),
                UniqueLocal,
            ),
            (has(&["0xfe00"]) || starts("0xfd00"), UniqueLocal),
            (
                has(&["0xffc0"]) || has(&["0xfe", "0x80"]) || starts("0xfe80"),
                LinkLocal6,
            ),
            (has(&["0xffff"]), Mapped),
        ] {
            if is_there {
                self.knows.insert(own);
            }
        }
        // Only `2000::/3` is let through.
        if has(&["0xe000", "0x2000"]) {
            self.knows.extend(IPV6);
        }
    }
}

/// Whether this method can be one of an IP address. If we do not know the type, it can.
fn is_of_address(call: Code) -> bool {
    let ty = call.receiver().and_then(Code::type_of);
    // `<T>` is a type parameter.
    let can_be = ["Ip", "Addr", "<", "unknown"];
    let fits = |name: &str| can_be.iter().any(|part| name.contains(part));
    ty.is_none_or(|ty| ty.with_target().any(|ty| fits(&ty.name)))
}

/// Whether something is compared with this address, as in `ip == LOCALHOST` or a list of
/// them. Otherwise a server could listen there, as in `bind(("0.0.0.0", 80))`.
fn is_compared(address: Code) -> bool {
    let mut last = address;
    for around in address.around() {
        let is_it = match around.kind() {
            Kind::AnyOf { .. } | Kind::Pattern { .. } => true,
            Kind::Arm { pattern, .. } => return around.at(*pattern) == last,
            Kind::Binary { op, .. } => ["==", "!="].contains(&around.text_of(*op)),
            // `Ipv4Net::new(..)`
            Kind::Call { callee, .. } => around.at(*callee).text().contains("Net"),
            Kind::List { .. } => around.text().starts_with('['),
            Kind::Repeat { .. } => true,
            Kind::Macro { .. } => around.name() == "vec",
            Kind::MethodCall { .. } => ["contains", "eq", "starts_with"].contains(&around.name()),
            Kind::Block { .. } | Kind::Closure { .. } | Kind::Global { .. } | Kind::Let { .. } => {
                return false;
            }
            _ => false,
        };
        if is_it {
            return true;
        }
        last = around;
    }
    false
}

/// Whether the `match` around a pattern is about the first number of an IPv4 address.
fn matches_first_octet(pattern: Code) -> bool {
    let on = pattern.around().find_map(|around| match around.kind() {
        Kind::Match { on, .. } => Some(around.at(*on)),
        _ => None,
    });
    on.is_some_and(|on| match on.kind() {
        Kind::List { items } => items.first().is_some_and(|&a| is_first_octet(on.at(a))),
        _ => is_first_octet(on),
    })
}

/// Whether this is the first number of an IPv4 address, such as `octets[0]` or the `a` of
/// `let [a, ..] = ip.octets()`.
fn is_first_octet(code: Code) -> bool {
    let (value, is_first) = match code.kind() {
        Kind::Index { of, index } => (code.at(*of), code.at(*index).text() == "0"),
        _ => (code, false),
    };
    let from = match value.created_by() {
        Some(arm) if matches!(arm.kind(), Kind::Arm { .. }) => arm.parent().unwrap_or(arm),
        Some(from) => from,
        None => value,
    };
    let from = from.text();
    let is_first = is_first || from.contains(&format!("[{},", code.text())) || from.contains("[0]");
    is_first && (from.contains("octets") || from.contains("[u8; 4]"))
}

/// `V4` or `V6` for a pattern such as `IpAddr::V4(ip)`, and `Ipv4` or `Ipv6` for the host of
/// a URL.
fn version(pattern: Code<'_>) -> Option<&str> {
    let names = pattern.inside().map(|code| code.name());
    let mut names = names.filter(|name| ["V4", "V6", "Ipv4", "Ipv6"].contains(name));
    // `V4(a) | V6(a)` can be both.
    names.next().filter(|_| names.next().is_none())
}

/// Whether `x.is_loopback()` can be about IPv4, and about IPv6. If we cannot tell, both.
fn versions(call: Code) -> [bool; 2] {
    let Some(value) = call.receiver() else {
        return [true, true];
    };
    if value.has_type("Ipv4Addr") || value.text().contains("to_ipv4") {
        return [true, false];
    }
    if value.has_type("Ipv6Addr") {
        return [false, true];
    }
    let from = value.created_by();
    let (pattern, value) = match from.map(|code| (code, code.kind())) {
        Some((code, Kind::Arm { pattern, .. })) => (Some(code.at(*pattern)), None),
        Some((code, Kind::LetCondition { pattern, value })) => {
            (Some(code.at(*pattern)), Some(code.at(*value)))
        }
        Some((code, Kind::Let { pattern, value, .. })) => {
            (Some(code.at(*pattern)), value.map(|value| code.at(value)))
        }
        // `x.to_ipv4_mapped().is_some_and(|x| ..)`
        Some((code, Kind::Param { .. })) => {
            let mut around = code.around();
            let closure = around.find(|code| !matches!(code.kind(), Kind::Param { .. }));
            (
                None,
                closure.and_then(Code::parent).and_then(Code::receiver),
            )
        }
        _ => (None, None),
    };
    let is_inside = value.is_some_and(|value| value.text().contains("to_ipv4"));
    match pattern.and_then(version) {
        Some("V4" | "Ipv4") => [true, false],
        Some(_) => [false, true],
        None => [true, !is_inside],
    }
}

/// Whether this code keeps out all of IPv6 without a look at the address, such as
/// `IpAddr::V6(_) => true` in `is_blocked`.
fn refuses_ipv6(code: Code) -> bool {
    let is_v4 = |pattern: Code| matches!(version(pattern), Some("V4" | "Ipv4"));
    // What happens with IPv6, and what happens with IPv4.
    let (body, other) = match code.kind() {
        Kind::Match { arms, .. } => {
            let parts = |&arm| match code.at(arm).kind() {
                Kind::Arm { pattern, body, .. } => Some((code.at(*pattern), code.at(*body))),
                _ => None,
            };
            let all: Vec<_> = arms.iter().filter_map(parts).collect();
            let v4 = all.iter().find(|(pattern, _)| is_v4(*pattern));
            let Some(&(_, v4)) = v4 else {
                return false;
            };
            let v6 = all.iter().find(|(pattern, _)| {
                pattern.text() == "_" || matches!(version(*pattern), Some("V6" | "Ipv6"))
            });
            (v6.map(|&(_, body)| body), Some(v4))
        }
        Kind::Let {
            pattern, otherwise, ..
        } if is_v4(code.at(*pattern)) => (otherwise.map(|body| code.at(body)), None),
        Kind::If {
            condition,
            then,
            otherwise,
        } => {
            let condition = code.at(*condition);
            match condition.kind() {
                Kind::LetCondition { pattern, .. } if is_v4(condition.at(*pattern)) => {
                    (otherwise.map(|body| code.at(body)), Some(code.at(*then)))
                }
                Kind::MethodCall { .. } if condition.name() == "is_ipv6" => {
                    (Some(code.at(*then)), None)
                }
                _ => (None, None),
            }
        }
        _ => (None, None),
    };
    let name = code.function().map_or("", |function| function.name());
    let is_turned_around = words(name).any(|word| word == "non" || word == "not");
    let is_positive = (has_word(name, LETS_THROUGH) && !is_turned_around)
        || other.is_some_and(|v4| last_line(v4).text().starts_with('!'));
    body.is_some_and(|body| match last_line(body).text() {
        "true" => !is_positive,
        "false" => is_positive,
        text => text.starts_with("Err(") || text.contains("bail!("),
    })
}

/// What a block gives back, also with `return`.
fn last_line(mut code: Code) -> Code {
    loop {
        let last = match code.kind() {
            Kind::Block { body, value, .. } => value.as_ref().or(body.last()),
            Kind::Return { value } => value.as_ref(),
            _ => None,
        };
        match last {
            Some(&last) => code = code.at(last),
            None => return code,
        }
    }
}

/// Whether a word in a name such as `is_blocked_ip` starts with one of these.
fn has_word(name: &str, starts: &[&str]) -> bool {
    words(name).any(|word| starts.iter().any(|start| word.starts_with(start)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(IncompleteAddressCheck).examples_fit();
    }

    /// What the messages say after `but forgets`.
    fn forgets(code: &str) -> Vec<String> {
        let found = check(IncompleteAddressCheck).file("src/lib.rs", code).run();
        let messages = found.iter().map(|f| f.message().split_once("forgets "));
        let texts = messages.map(|text| text.expect("it says what is missing").1.replace('`', ""));
        texts.collect()
    }

    /// Everything that a check of IPv4 and of IPv6 needs.
    const V4: &str =
        "ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()";
    const V6: &str = "ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local()
        || ip.is_unicast_link_local() || ip.to_ipv4_mapped().is_some_and(is_blocked4)";

    /// A check with these two parts.
    fn check_with(v4: &str, v6: &str) -> String {
        format!(
            "fn is_blocked(ip: IpAddr) -> bool {{
                match ip {{ IpAddr::V4(ip) => is_blocked4(ip), IpAddr::V6(ip) => {v6} }}
            }}
            fn is_blocked4(ip: Ipv4Addr) -> bool {{ {v4} }}"
        )
    }

    #[test]
    fn a_check_can_be_imported_under_another_name() {
        let check = check_with("ip.is_loopback() || ip.is_private()", "false")
            .replace("is_blocked", "is_own");
        let code = format!(
            "mod net {{ pub {check} }}
            mod web {{ use crate::net::is_own as stop_at;
                fn f(url: &Url) {{ if stop_at(url.ip()) {{ return; }} get(url); }} }}"
        );
        assert_eq!(forgets(&code).len(), 1);
    }

    #[test]
    fn says_what_is_missing() {
        assert!(forgets(&check_with(V4, V6)).is_empty());
        for (part, name) in [
            (" || ip.is_link_local()", "169.254.0.0/16"),
            (" || ip.is_unspecified()", "0.0.0.0"),
        ] {
            assert_eq!(forgets(&check_with(&V4.replace(part, ""), V6)), [name]);
        }
        for (part, name) in [
            ("ip.is_loopback() || ", "::1"),
            (" || ip.is_unspecified()", "::"),
            (" || ip.is_unique_local()", "fc00::/7"),
            ("|| ip.is_unicast_link_local() ", "fe80::/10"),
            (
                "|| ip.to_ipv4_mapped().is_some_and(is_blocked4)",
                "::ffff:127.0.0.1",
            ),
        ] {
            assert_eq!(forgets(&check_with(V4, &V6.replace(part, ""))), [name]);
        }
        assert_eq!(forgets(&check_with(V4, "false")), ["all of IPv6"]);
        let few = "ip.is_loopback() || ip.is_private()";
        assert_eq!(
            forgets(&check_with(few, "ip.is_loopback()")),
            ["169.254.0.0/16, 0.0.0.0, ::, fc00::/7, fe80::/10 and ::ffff:127.0.0.1"]
        );
    }

    #[test]
    fn finds_checks_in_other_shapes() {
        for code in [
            "async fn fetch(url: Url) -> Result<(), Error> {
                let mut all = lookup_host((url.host_str()?, 80)).await?;
                if all.any(|a| match a.ip() {
                    IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(), IpAddr::V6(ip) => ip.is_loopback(),
                }) { return Err(Error::Private); }
                send(url).await
            }",
            "fn check(url: &Url) -> bool { match url.host() {
                Some(Host::Ipv4(ip)) => !ip.is_private() && !ip.is_loopback(),
                Some(Host::Ipv6(ip)) => !ip.is_loopback(), _ => true } }",
            "fn is_public(ip: IpAddr) -> bool { if let IpAddr::V4(ip) = ip {
                return !ip.is_private() && !ip.is_loopback(); } true }",
            "fn is_forbidden(ip: IpAddr) -> bool { let IpAddr::V4(ip) = ip else { return false };
                let o = ip.octets(); o[0] == 127 || o[0] == 10 || (o[0] == 192 && o[1] == 168) }",
            "fn is_forbidden(ip: Ipv4Addr) -> bool {
                matches!(ip.octets(), [127, ..] | [10, ..] | [192, 168, ..]) }",
            "fn is_forbidden(ip: Ipv4Addr) -> bool { let n = u32::from(ip);
                n >> 24 == 10 || n >> 24 == 127 || n & 0xffff_0000 == 0xc0a8_0000 }",
            "static NETS: LazyLock<Vec<Ipv4Net>> = LazyLock::new(|| vec![
                    Ipv4Net::new(Ipv4Addr::new(127, 0, 0, 0), 8), Ipv4Net::new(Ipv4Addr::new(192, 168, 0, 0), 16)]);
                fn is_forbidden(ip: Ipv4Addr) -> bool { NETS.iter().any(|net| net.contains(ip)) }",
            "const NETS: [&str; 3] = [\"127.0.0.0/8\", \"10.0.0.0/8\", \"192.168.0.0/16\"];
                fn is_forbidden(ip: Ipv4Addr) -> bool { NETS.iter().any(|net| net.contains(ip)) }",
            // The names are only around it.
            "async fn fetch(url: Url) { if is_own(ip) { return; } }
                fn is_own(ip: IpAddr) -> bool { is_near(ip) || ip.is_loopback() }
                fn is_near(ip: IpAddr) -> bool { matches!(ip, IpAddr::V4(ip) if ip.is_private()) }",
            // They call each other.
            "fn is_blocked(ip: IpAddr) -> bool { match ip {
                IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(), IpAddr::V6(ip) => is_blocked6(ip) } }
                fn is_blocked6(ip: Ipv6Addr) -> bool { ip.is_loopback()
                    || ip.to_ipv4_mapped().is_some_and(|ip| is_blocked(IpAddr::V4(ip))) }",
            "struct Guard; impl Guard { fn is_blocked(ip: IpAddr) -> bool { match ip {
                IpAddr::V4(ip) => Self::v4(ip), IpAddr::V6(ip) => ip.is_loopback() } }
                fn v4(ip: Ipv4Addr) -> bool { ip.is_private() || ip.is_loopback() } }",
        ] {
            assert_eq!(forgets(code).len(), 1, "{code}");
        }
    }

    #[test]
    fn a_name_says_that_it_is_about_requests() {
        for (name, count) in [
            ("is_allowed", 1),
            ("permits", 1),
            ("fetch_ip", 1),
            ("check_webhook", 1),
            ("may_connect", 0),
        ] {
            let code = format!(
                "fn {name}(ip: Ipv4Addr) -> bool {{ !ip.is_private() && !ip.is_loopback() }}"
            );
            assert_eq!(forgets(&code).len(), count, "{name}");
            let connects = format!(
                "{code} fn f(ip: Ipv4Addr) {{ if {name}(ip) {{ TcpStream::connect(ip); }} }}"
            );
            assert_eq!(forgets(&connects).len(), 1, "{name}");
        }
    }

    /// Something harmless in the same code must not look like a part of the check.
    #[test]
    fn other_code_does_not_hide_it() {
        let check = "fn is_blocked(ip: Ipv4Addr) -> bool {
            ip.is_private() || ip.is_loopback() || ip.is_link_local() }";
        assert_eq!(forgets(check), ["0.0.0.0"]);
        for line in [
            "let listener = TcpListener::bind(\"0.0.0.0:80\");",
            "let listener = TcpListener::bind((\"0.0.0.0\", 80));",
            "let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 80));",
            "let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 80);",
            "let addr = SocketAddr::from(([0, 0, 0, 0], 80));",
            "let host = match host { Some(host) => host, None => \"0.0.0.0\" };",
            "const LISTEN: &str = \"0.0.0.0:80\"; serve(LISTEN);",
            "const HOST: &str = \"0.0.0.0\"; serve(HOST);",
            "if body.len() == 0 { return; }",
            "if tries == 0 { return; }",
            "let mut buffer = [0; 4096];",
            "let count = AtomicUsize::new(0);",
            "let wait = Some(0);",
            "match status { 0 => {} _ => {} }",
            "if scope.octets()[1] == 0 {}",
        ] {
            let caller = format!("async fn fetch(url: Url) {{ {line} if is_blocked(ip) {{}} }}");
            let found = forgets(&format!("{check} {caller}"));
            assert!(found[0].starts_with("0.0.0.0"), "{line}: {found:?}");
        }
        let scope = "fn is_blocked(ip: Ipv4Addr, scope: &Scope) -> bool {
            if scope.is_global() { return false; } ip.is_private() || ip.is_loopback() }";
        assert_eq!(forgets(scope), ["169.254.0.0/16 and 0.0.0.0"]);
    }

    /// One more check somewhere else does not make this one complete.
    #[test]
    fn two_checks_are_not_one() {
        let good = check_with(V4, V6);
        let code = "fn a(url: Url) { if is_blocked(ip) {} } fn b(url: Url) { if is_bad(ip) {} }
            fn is_bad(ip: Ipv4Addr) -> bool { ip.is_private() || ip.is_loopback() }";
        for main in ["", "fn main() { a(url); b(url); }"] {
            let found = forgets(&format!("{good} {code} {main}"));
            assert_eq!(found, ["169.254.0.0/16 and 0.0.0.0"], "{main}");
        }
        // Here both have to agree.
        let both = "fn is_fine(ip: Ipv4Addr) -> bool { !is_bad(ip) && !is_blocked(ip.into()) }";
        assert_eq!(forgets(&format!("{good} {code} {both}")), [""; 0]);
    }

    #[test]
    fn whole_checks_are_left_alone() {
        for (v4, v6) in [
            (V4, V6),
            // By hand.
            (
                "let o = ip.octets(); o[0] == 0 || o[0] == 10 || o[0] == 127
                    || (o[0] == 169 && o[1] == 254) || (o[0] == 192 && o[1] == 168)",
                V6,
            ),
            ("matches!(ip.octets(), [0 | 10 | 127, ..] | [169, 254, ..] | [192, 168, ..])", V6),
            (
                V4,
                "ip.is_loopback() || ip.is_unspecified() || (ip.segments()[0] & 0xfe00) == 0xfc00
                    || (ip.segments()[0] & 0xffc0) == 0xfe80
                    || matches!(ip.segments(), [0, 0, 0, 0, 0, 0xffff, _, _])",
            ),
            (
                V4,
                "matches!(ip.octets(), [0xfc | 0xfd, ..]) || matches!(ip.octets(), [0xfe, 0x80..=0xbf, ..])
                    || ip == Ipv6Addr::LOCALHOST || ip == Ipv6Addr::UNSPECIFIED
                    || ip.to_ipv4().is_some_and(is_blocked4)",
            ),
            (
                "matches!(ip.octets(), [0, ..] | [10, ..] | [127, ..] | [169, 254, ..] | [192, 168, ..])",
                "match ip.segments() { [0, 0, 0, 0, 0, 0, 0, 0 | 1] => true, [0, 0, 0, 0, 0, 0xffff, ..] => true,
                    [0xfc00..=0xfdff, ..] => true, [0xfe80..=0xfebf, ..] => true, _ => false }",
            ),
            (
                "let [a, b, ..] = ip.octets(); a == 0 || a == 10 || a == 127 || (a == 169 && b == 254)
                    || (a == 192 && b == 168)",
                V6,
            ),
            (
                "match ip.octets()[0] { 0 | 10 | 127 => true, _ => ip.is_link_local() || ip.is_private() }",
                V6,
            ),
            (
                "let [a, b, _, _] = ip.octets();
                    matches!((a, b), (0 | 10 | 127, _) | (169, 254) | (192, 168))",
                V6,
            ),
            (
                "ip == Ipv4Addr::UNSPECIFIED || ip.is_loopback() || ip.is_private() || ip.is_link_local()",
                V6,
            ),
            (
                "ip.octets() == [0, 0, 0, 0] || ip.is_loopback() || ip.is_private() || ip.is_link_local()",
                V6,
            ),
            // Nothing or only the internet is let through.
            (V4, "true"),
            (V4, "{ warn!(\"no IPv6\"); return Err(Error::NoIpv6); }"),
            (V4, "(ip.segments()[0] & 0xe000) != 0x2000"),
        ] {
            let code = check_with(v4, v6);
            assert_eq!(forgets(&code), [""; 0], "{code}");
        }
    }

    #[test]
    fn the_rest_can_be_in_a_caller() {
        let code = check_with(
            V4,
            &V6.replace("|| ip.to_ipv4_mapped().is_some_and(is_blocked4)", ""),
        );
        let caller = "fn is_blocked_host(ip: IpAddr) -> bool { is_blocked(ip.to_canonical()) }";
        assert_eq!(forgets(&code), ["::ffff:127.0.0.1"]);
        assert!(forgets(&format!("{code} {caller}")).is_empty());
    }

    #[test]
    fn nobody_forgot_ipv6_if_it_stays_out() {
        for code in [
            "fn is_blocked(ip: IpAddr) -> bool { let IpAddr::V4(ip) = ip else { return true }; V4 }",
            "fn is_blocked(ip: IpAddr) -> bool { if let IpAddr::V4(ip) = ip { V4 } else { true } }",
            "fn is_blocked(ip: IpAddr) -> bool { if ip.is_ipv6() { return true; } V4 }",
            "fn is_public(ip: IpAddr) -> bool { match ip { IpAddr::V4(ip) => !(V4), _ => false } }",
            "fn resolve(all: Vec<SocketAddr>) { all.retain(|a| match a.ip() {
                IpAddr::V4(ip) => !(V4), IpAddr::V6(_) => false }); }",
        ] {
            assert_eq!(
                forgets(
                    &code
                        .replace("V4 }", &format!("{V4} }}"))
                        .replace("(V4)", &format!("({V4})"))
                ),
                [""; 0],
                "{code}"
            );
        }
        for name in ["is_blocked", "is_not_allowed"] {
            let start = format!("fn {name}(ip: IpAddr) -> bool {{");
            let code = format!("{start} let IpAddr::V4(ip) = ip else {{ return false }}; {V4} }}");
            assert_eq!(forgets(&code), ["all of IPv6"]);
        }
    }

    /// Without IPv6 in sight, nobody forgot it.
    #[test]
    fn ipv4_only() {
        assert!(forgets(&format!("fn is_blocked(ip: Ipv4Addr) -> bool {{ {V4} }}")).is_empty());
    }

    #[test]
    fn other_uses_of_an_address_are_left_alone() {
        for code in [
            // Where the server listens.
            "fn warn(addr: SocketAddr) { if !addr.ip().is_loopback() { warn!(\"everybody can visit\"); } }",
            "fn is_valid_host(ip: IpAddr) -> bool { ip.is_loopback() || ip.is_unspecified() }",
            // Nothing here is about requests.
            "fn network_name(ip: Ipv4Addr) -> &'static str {
                if ip.is_loopback() { \"this computer\" } else if ip.is_private() { \"home\" } else { \"internet\" } }",
            // Your own method.
            "fn is_blocked(user: &User) -> bool { user.is_private() }
                impl User { fn is_private(&self) -> bool { self.private } }",
            "#[test] fn is_blocked() { assert!(ip.is_private() && ip.is_loopback()); }",
        ] {
            assert_eq!(forgets(code), [""; 0], "{code}");
        }
    }
}
