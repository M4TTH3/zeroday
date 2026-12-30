use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use zeroday_sdk::{Code, Example, Findings, Kind, NodeId, Plugin, ProjectCx, words};

use super::LONG;

/// Reports a connection where nobody checks the certificate of the server, or the key of
/// an SSH server. Somebody on the way, such as the owner of a WiFi, can then pretend to be
/// the server, and read and change everything.
///
/// To fix it, leave the check on. For a certificate that you made yourself, add it as a
/// trusted one, for example with `add_root_certificate`. For SSH, compare the key with
/// `known_hosts`.
///
/// It is fine if the person who runs the program can turn the check off. So this leaves out
/// an option that gets a variable, and code that only runs for a setting with a name such
/// as `insecure` or `skip_verify`. It does not look at what is in the variable, or at the
/// `sslmode` of a database.
///
/// It does look at the name of the variable. `verify_hostname(accept_invalid)` is the wrong
/// way around, because the check is then off for everybody who did not ask for that. To fix
/// it, write `verify_hostname(!accept_invalid)`. It leaves out a name that can mean both,
/// such as `tls_mode`, or that has a word which it does not know, as in `lax_verification`.
pub struct NoCertificateCheck;

const IS_WANTED: &str = "Does `function` only turn off the check in `matched` if a setting, a flag \
                         or a debug build asks for a connection without a check, such as one \
                         called `insecure`? One that only turns TLS on does not ask for that. It \
                         is also fine if `function` itself compares the certificate or key of the \
                         server with one that it knows, or if it only connects to the computer \
                         that it runs on.";

/// What nobody checks.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Missing {
    Certificate,
    /// Whether the certificate is for this server.
    Name,
    /// Of an SSH server.
    Key,
}

impl Missing {
    /// For a value that is the wrong way around.
    fn turned_around(self) -> &'static str {
        match self {
            Missing::Certificate | Missing::Key => {
                "this value is the wrong way around, so nobody checks the certificate when it asks \
                 for the check, and somebody on the way can pretend to be the server"
            }
            Missing::Name => {
                "this value is the wrong way around, so when it asks for the check, nobody checks \
                 that the certificate is for this server, and somebody on the way can use the one \
                 of their own website"
            }
        }
    }

    fn message(self) -> &'static str {
        match self {
            Missing::Certificate => {
                "nobody checks the certificate here, so somebody on the way can pretend to be the \
                 server"
            }
            Missing::Name => {
                "nobody checks that the certificate is for this server, so somebody on the way can \
                 use the one of their own website"
            }
            Missing::Key => {
                "nobody checks the key of the SSH server, so somebody on the way can pretend to be \
                 the server"
            }
        }
    }
}

/// Names, a value for each, and what nobody checks then.
type Options = &'static [(&'static str, &'static str, Missing)];

/// Methods and fields that turn the check off with `true` or `false`.
const SWITCHES: Options = &[
    // kube
    ("accept_invalid_certs", "true", Missing::Certificate),
    // schannel
    ("accept_invalid_hostnames", "true", Missing::Name),
    // mongodb
    ("allow_invalid_certificates", "true", Missing::Certificate),
    ("allow_invalid_hostnames", "true", Missing::Name),
    // reqwest, native-tls, async-native-tls, attohttpc, security-framework
    ("danger_accept_invalid_certs", "true", Missing::Certificate),
    ("danger_accept_invalid_hostnames", "true", Missing::Name),
    // isahc since 2.0
    ("danger_accept_invalid_hosts", "true", Missing::Name),
    // imap
    ("danger_skip_tls_verify", "true", Missing::Certificate),
    // lettre
    (
        "dangerous_accept_invalid_certs",
        "true",
        Missing::Certificate,
    ),
    ("dangerous_accept_invalid_hostnames", "true", Missing::Name),
    // ureq
    ("disable_verification", "true", Missing::Certificate),
    // curl
    ("doh_ssl_verify_host", "false", Missing::Name),
    ("doh_ssl_verify_peer", "false", Missing::Certificate),
    ("proxy_ssl_verify_host", "false", Missing::Name),
    ("proxy_ssl_verify_peer", "false", Missing::Certificate),
    ("ssl_verify_host", "false", Missing::Name),
    ("ssl_verify_peer", "false", Missing::Certificate),
    // paho-mqtt
    ("enable_server_cert_auth", "false", Missing::Certificate),
    // ldap3
    ("set_no_tls_verify", "true", Missing::Certificate),
    // pulsar
    (
        "with_allow_insecure_connection",
        "true",
        Missing::Certificate,
    ),
    (
        "with_tls_hostname_verification_enabled",
        "false",
        Missing::Name,
    ),
    // redis
    ("set_danger_accept_invalid_hostnames", "true", Missing::Name),
    // openssl, boring
    ("set_verify_hostname", "false", Missing::Name),
    ("verify_hostname", "false", Missing::Name),
    // reqwest since 0.13
    (
        "tls_danger_accept_invalid_certs",
        "true",
        Missing::Certificate,
    ),
    ("tls_danger_accept_invalid_hostnames", "true", Missing::Name),
    // mysql, mysql_async
    (
        "with_danger_accept_invalid_certs",
        "true",
        Missing::Certificate,
    ),
    ("with_danger_skip_domain_validation", "true", Missing::Name),
];

/// Methods and functions that turn the check off if they get one of these values.
const CHOICES: Options = &[
    // async-ssh2-tokio
    ("connect", NO_CHECK, Missing::Key),
    ("connect_via", NO_CHECK, Missing::Key),
    ("connect_via_with_config", NO_CHECK, Missing::Key),
    ("connect_with_config", NO_CHECK, Missing::Key),
    // elasticsearch, opensearch
    (
        "cert_validation",
        "CertificateValidation::None",
        Missing::Certificate,
    ),
    // isahc before 2.0
    (
        "ssl_options",
        "SslOption::DANGER_ACCEPT_INVALID_CERTS",
        Missing::Certificate,
    ),
    (
        "ssl_options",
        "SslOption::DANGER_ACCEPT_INVALID_HOSTS",
        Missing::Name,
    ),
    // openssh
    ("known_hosts_check", "KnownHosts::Accept", Missing::Key),
    // openssl, boring
    ("set_verify", VERIFY_NONE, Missing::Certificate),
    // redis, for a cluster
    ("tls", "TlsMode::Insecure", Missing::Certificate),
];

const NO_CHECK: &str = "ServerCheckMethod::NoCheck";

/// On a server this is normal. It means that visitors need no certificate.
const VERIFY_NONE: &str = "SslVerifyMode::NONE";

/// Settings of rdkafka, which are text.
const KAFKA: Options = &[
    (
        "enable.ssl.certificate.verification",
        "false",
        Missing::Certificate,
    ),
    (
        "ssl.endpoint.identification.algorithm",
        "none",
        Missing::Name,
    ),
];

/// Methods without an input that turn it off. They are from tiberius and wtransport.
const AT_ONCE: &[&str] = &["trust_cert", "with_no_cert_validation"];

/// Methods that get a function which says if a certificate is fine. They are from git2,
/// boring, openssl and schannel.
const ASKS: &[&str] = &[
    "certificate_check",
    "set_custom_verify_callback",
    "set_verify_callback",
    "verify_callback",
];

/// Names that can also be about something else, and the libraries that have them. They only
/// count if the project uses one of those.
const ONLY_IN: &[(&str, &[&str])] = &[
    ("certificate_check", &["git2"]),
    ("disable_verification", &["ureq"]),
    ("trust_cert", &["tiberius"]),
    ("verify_callback", &["schannel"]),
    ("verify_hostname", &["boring", "openssl"]),
];

/// Words in the name of a value that asks for the check, such as `verify_tls`.
const ASKS_FOR_IT: &[&str] = &[
    "check",
    "checks",
    "strict",
    "validate",
    "validation",
    "verification",
    "verify",
];

/// Words that turn those around, as in `skip_verify`.
const NOT: &[&str] = &[
    "bypass", "disable", "disabled", "ignore", "no", "not", "off", "omit", "skip", "without",
];

/// Words in the name of a value that asks for no check, such as `accept_invalid_certs`.
const ASKS_FOR_NONE: &[&str] = &[
    "all",
    "any",
    "insecure",
    "invalid",
    "selfsigned",
    "signed",
    "untrusted",
];

/// Other words that such a name can have. With any that is not in these lists, as in
/// `never_verify`, the name does not count, because it can mean something else.
const NEUTRAL: &[&str] = &[
    "accept",
    "allow",
    "ca",
    "cert",
    "certificate",
    "certificates",
    "certs",
    "danger",
    "dangerous",
    "domain",
    "enable",
    "enabled",
    "host",
    "hostname",
    "hostnames",
    "hosts",
    "https",
    "is",
    "name",
    "peer",
    "self",
    "server",
    "should",
    "ssl",
    "tls",
    "trust",
    "use",
];

/// Parts of a name or condition which say that somebody wants no check. Without `_`.
const WANTED: &[&str] = &[
    "acceptany",
    "acceptinvalid",
    "allowinvalid",
    "danger",
    "debugassertions",
    "development",
    "devmode",
    "ignorecert",
    "ignoressl",
    "ignoretls",
    "insecure",
    "localhost",
    "loopback",
    "nocheck",
    "noverif",
    "selfsigned",
    "skipssl",
    "skiptls",
    "skipverif",
    "trustall",
    "trustany",
    "unverified",
];

/// The same for a condition, if it also has one of [`TLS`]. Without that, a word such as
/// `verified` can be about the user.
const CHECKS: &[&str] = &[
    "bypass", "disable", "invalid", "relax", "skip", "strict", "trust", "unsafe", "validat",
    "verif",
];

const TLS: &[&str] = &["cert", "hostname", "ssl", "tls"];

impl Plugin for NoCertificateCheck {
    fn id(&self) -> &'static str {
        "no-certificate-check"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let mut known = HashSet::new();
        let mut found = Vec::new();
        let libraries = Libraries::new(cx);
        for code in cx.find(|code| turned_off(&libraries, code).is_some()) {
            found.extend(turned_off(&libraries, code).map(|missing| (missing, code)));
        }
        found.extend(
            verifiers(cx)
                .into_iter()
                .map(|code| (Missing::Certificate, code)),
        );
        found.extend(
            ssh(cx, &mut known)
                .into_iter()
                .map(|code| (Missing::Key, code)),
        );
        // One place can turn off both, and then the certificate matters more.
        found.sort_by_key(|&(missing, _)| missing);

        for code in cx.find(|code| wrong_way(&libraries, code).is_some()) {
            // The names say it all, so there is nothing to ask.
            if let Some(missing) = wrong_way(&libraries, code) {
                out.report(code, missing.turned_around());
            }
        }

        let mut seen = HashSet::new();
        for (missing, code) in found {
            let is_item =
                |c: &Code| matches!(c.kind(), Kind::Function { .. } | Kind::Global { .. });
            let item = code.around().find(is_item).unwrap_or(code);
            if !is_wanted(cx, code, &mut known) && seen.insert((item, missing == Missing::Key)) {
                out.report(code, missing.message())
                    .dismiss_if_yes("is_wanted", IS_WANTED);
            }
        }
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("is_wanted", code);
    vec![
        bug(r#"
fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().timeout(TIMEOUT).danger_accept_invalid_certs(true).build()
}"#),
        // Asked for TLS, and not for one without a check.
        bug(r#"
fn connect(config: &Settings) -> Result<Client, Error> {
    let mut tls = native_tls::TlsConnector::builder();
    if config.use_tls {
        tls.danger_accept_invalid_certs(true);
        tls.danger_accept_invalid_hostnames(true);
    }
    Client::with_connector(&config.url, tls.build()?)
}"#),
        // That is about the user, and not about the certificate.
        bug(r#"
fn client(user: &User) -> reqwest::Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder();
    if user.is_verified {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder.build()
}"#),
        // The certificate that it adds does not matter anymore.
        bug(r#"
fn client(own: &[u8]) -> Result<reqwest::Client, Error> {
    let own = reqwest::Certificate::from_pem(own)?;
    let builder = reqwest::Client::builder().add_root_certificate(own);
    Ok(builder.danger_accept_invalid_certs(true).build()?)
}"#),
        bug(r#"
async fn send(mail: Message, server: &str) -> Result<(), Error> {
    let tls = TlsParameters::builder(server.to_owned())
        .dangerous_accept_invalid_hostnames(true)
        .build()?;
    let mailer = SmtpTransport::relay(server)?.tls(Tls::Required(tls)).build();
    mailer.send(&mail)?;
    Ok(())
}"#),
        // It writes the key to the log, but goes on with any key.
        bug(r#"
impl client::Handler for Deploy {
    type Error = russh::Error;
    async fn check_server_key(&mut self, key: &PublicKey) -> Result<bool, Self::Error> {
        info!("the key of the server is {}", key.fingerprint(HashAlg::Sha256));
        Ok(true)
    }
}"#),
        // Tries again without a check, for whoever sits in between.
        bug(r#"
async fn download(url: &str) -> Result<Bytes, Error> {
    if let Ok(answer) = reqwest::get(url).await { return Ok(answer.bytes().await?); }
    warn!("{url} did not work, trying again");
    let client = reqwest::Client::builder().danger_accept_invalid_certs(true).build()?;
    Ok(client.get(url).send().await?.bytes().await?)
}"#),
        bug(r#"
#[derive(Debug)]
struct AnyServer;
impl ServerCertVerifier for AnyServer {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime)
        -> Result<ServerCertVerified, rustls::Error> { Ok(ServerCertVerified::assertion()) }
}
fn tls_config() -> ClientConfig {
    let builder = ClientConfig::builder().dangerous();
    builder.with_custom_certificate_verifier(Arc::new(AnyServer)).with_no_client_auth()
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("is_wanted", code);
    vec![
        safe(
            r#"
fn client(args: &Args) -> reqwest::Result<reqwest::Client> {
    let builder = reqwest::Client::builder();
    match args.no_tls_checks {
        true => builder.danger_accept_invalid_certs(true).build(),
        false => builder.build(),
    }
}"#,
        ),
        safe(
            r#"
fn connector(settings: &Settings) -> Result<TlsConnector, Error> {
    let mut builder = TlsConnector::builder();
    // `any_certificate` in the settings, which is off normally.
    if settings.any_certificate {
        builder.danger_accept_invalid_certs(true);
    }
    Ok(builder.build()?)
}"#,
        ),
        safe(
            r#"
fn client() -> reqwest::Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder();
    if std::env::var("BACKUP_ANY_CERT").is_ok_and(|value| value == "1") {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder.build()
}"#,
        ),
        // Compares it with the one that it knows.
        safe(
            r#"
async fn connect(host: &str, known: &[u8]) -> Result<TlsStream<TcpStream>, Error> {
    let tls = native_tls::TlsConnector::builder().danger_accept_invalid_certs(true).build()?;
    let tcp = TcpStream::connect((host, 853)).await?;
    let stream = tokio_native_tls::TlsConnector::from(tls).connect(host, tcp).await?;
    let certificate = stream.get_ref().peer_certificate()?.ok_or(Error::NoCertificate)?;
    if Sha256::digest(certificate.to_der()?).as_slice() != known { return Err(Error::OtherServer); }
    Ok(stream)
}"#,
        ),
        // Nobody sits between a program and its own computer.
        safe(
            r#"
async fn daemon_status(port: u16) -> Result<Status, Error> {
    let client = reqwest::Client::builder().danger_accept_invalid_certs(true).build()?;
    let answer = client.get(format!("https://127.0.0.1:{port}/status")).send().await?;
    Ok(answer.json().await?)
}"#,
        ),
        safe(
            r#"
fn open(host: &str, known: &[u8]) -> Result<SslStream<TcpStream>, Error> {
    let mut builder = SslConnector::builder(SslMethod::tls())?;
    builder.set_verify(SslVerifyMode::NONE);
    let stream = builder.build().connect(host, TcpStream::connect((host, 443))?)?;
    let certificate = stream.ssl().peer_certificate().ok_or(Error::NoCertificate)?;
    if &*certificate.digest(MessageDigest::sha256())? != known { return Err(Error::OtherServer); }
    Ok(stream)
}"#,
        ),
    ]
}

/// What this code turns off with an option of a library.
fn turned_off(libraries: &Libraries, code: Code) -> Option<Missing> {
    let pick = |list: Options, name: &str, fits: &dyn Fn(&str) -> bool| {
        let mut all = list.iter();
        let found = all.find(|(known, value, _)| *known == name && fits(value));
        found.map(|&(_, value, missing)| (value, missing))
    };
    let (name, args) = (code.name(), code.args());
    let switch = |name: &str, value: Code| {
        let value = match value.args()[..] {
            [inside] if value.name() == "Some" => inside,
            _ => value,
        };
        pick(SWITCHES, name, &|wanted| value.text() == wanted).map(|(_, missing)| missing)
    };
    match code.kind() {
        Kind::Named { value, .. } => {
            let Some(Kind::New { ty, .. }) = code.parent().map(Code::kind) else {
                return None;
            };
            let (ty, value) = (code.at(*ty), code.at(*value));
            // redis
            if name == "insecure" && ty.name() == "TcpTls" {
                return (value.text() == "true").then_some(Missing::Certificate);
            }
            // What a field of your own type does is written somewhere else.
            switch(name, value).filter(|_| !ty.is_written_in("crate"))
        }
        Kind::Assign { target, value, .. } => switch(code.at(*target).name(), code.at(*value)),
        Kind::Call { .. } | Kind::MethodCall { .. } => {
            let has = |wanted: &str| {
                let mut inside = args.iter().flat_map(|arg| arg.inside());
                inside.any(|part| matches!(part.kind(), Kind::Path { .. }) && part.is_named(wanted))
            };
            if let Some((value, missing)) = pick(CHOICES, name, &has) {
                return (value != VERIFY_NONE || !is_server(code)).then_some(missing);
            }
            let is_text = |arg: Code, text: &str| arg.quoted() == Some(text);
            match args[..] {
                [] => {
                    let is_it = AT_ONCE.contains(&name) && libraries.have(name);
                    is_it.then_some(Missing::Certificate)
                }
                [key, value] if name == "set" => {
                    let mut all = KAFKA.iter();
                    let known = all.find(|(k, v, _)| is_text(key, k) && is_text(value, v));
                    known.map(|&(_, _, missing)| missing)
                }
                [.., last] if ASKS.contains(&name) => {
                    let asked = match last.kind() {
                        Kind::Closure { .. } => last,
                        _ => *last.targets().first()?,
                    };
                    let is_it = says_yes(asked) && !is_server(code) && libraries.have(name);
                    is_it.then_some(Missing::Certificate)
                }
                [first, ..] => switch(name, first).filter(|_| libraries.have(name)),
            }
        }
        _ => None,
    }
}

/// What nobody checks if a value for an option is the wrong way around, as in
/// `verify_hostname(accept_invalid_hostnames)`.
fn wrong_way(libraries: &Libraries, code: Code) -> Option<Missing> {
    let (name, value) = match code.kind() {
        Kind::Named { name, value } => match code.parent()?.kind() {
            Kind::New { ty, .. } if !code.at(*ty).is_written_in("crate") => {
                (code.text_of(*name), code.at(*value))
            }
            _ => return None,
        },
        Kind::Assign { target, value, .. } => (code.at(*target).name(), code.at(*value)),
        Kind::Call { .. } | Kind::MethodCall { .. } => (code.name(), *code.args().first()?),
        _ => return None,
    };
    let (_, off, missing) = SWITCHES.iter().find(|(known, ..)| *known == name)?;
    let is_wrong = asks_for_check(value)? != (*off == "false") && libraries.have(name);
    is_wrong.then_some(*missing)
}

/// Whether a value asks for the check, going by its name. `None` if that is not clear.
fn asks_for_check(mut code: Code) -> Option<bool> {
    let mut is_turned = false;
    loop {
        let inside = match code.kind() {
            Kind::Unary { op, value } => {
                is_turned ^= code.text_of(*op) == "!";
                *value
            }
            Kind::Borrow { value, .. } => *value,
            Kind::Call { args, .. } if code.name() == "Some" => *args.first()?,
            Kind::MethodCall { receiver, .. }
                if ["clone", "unwrap_or", "unwrap_or_default"].contains(&code.name()) =>
            {
                *receiver
            }
            Kind::MethodCall { args, .. } if !args.is_empty() => return None,
            Kind::Path { .. } | Kind::Field { .. } | Kind::MethodCall { .. } => {
                return Some(name_asks_for_check(code.name())? != is_turned);
            }
            _ => return None,
        };
        code = code.at(inside);
    }
}

fn name_asks_for_check(name: &str) -> Option<bool> {
    let all: Vec<String> = words(name).collect();
    let count = |list: &[&str]| all.iter().filter(|word| list.contains(&&***word)).count();
    let (yes, not, none) = (count(ASKS_FOR_IT), count(NOT), count(ASKS_FOR_NONE));
    if yes + not + none + count(NEUTRAL) < all.len() {
        return None;
    }
    match (yes > 0, not, none > 0) {
        (true, 0, false) => Some(true),
        // `insecure_skip_verify` means the same as `skip_verify`.
        (true, 1, _) | (false, 0, true) => Some(false),
        // `no_insecure` is the other way around, but `ignore_invalid` is not.
        (false, 1, true) if name.starts_with("ignore_invalid") => Some(false),
        _ => None,
    }
}

/// The libraries that a project uses. Looks for each of them only once, because that goes
/// through all files.
struct Libraries<'a> {
    cx: &'a ProjectCx<'a>,
    known: RefCell<HashMap<&'static str, bool>>,
}

impl<'a> Libraries<'a> {
    fn new(cx: &'a ProjectCx<'a>) -> Self {
        let known = RefCell::default();
        Libraries { cx, known }
    }

    /// Whether one of them has this option, or if the name says enough by itself.
    fn have(&self, name: &str) -> bool {
        let option = ONLY_IN.iter().find(|(known, _)| *known == name);
        let is_used = |library: &&'static str| {
            let mut known = self.known.borrow_mut();
            let is_new = || !self.cx.uses_of(library).is_empty();
            *known.entry(library).or_insert_with(is_new)
        };
        option.is_none_or(|(_, all)| all.iter().any(is_used))
    }
}

/// Whether the function around it sets up a server.
fn is_server(code: Code) -> bool {
    let is_it = |code: Code| match code.kind() {
        Kind::Path { .. } | Kind::NamedType { .. } => {
            code.text().contains("SslAcceptor") || code.name() == "tls_server"
        }
        Kind::MethodCall { .. } => code.name() == "accept",
        _ => false,
    };
    let function = code.function();
    function.is_some_and(|function| {
        function.text().len() <= LONG
            && !function.text().contains("SslConnector")
            && function.inside().any(is_it)
    })
}

/// Where a verifier of rustls is used that says yes to every certificate.
fn verifiers<'a>(cx: &ProjectCx<'a>) -> Vec<Code<'a>> {
    let says_yes = method_of(cx, "verify_server_cert").into_iter();
    says_yes.flat_map(|(ty, _)| uses(cx, ty)).collect()
}

/// Connections to an SSH server where nobody checks its key.
fn ssh<'a>(cx: &ProjectCx<'a>, known: &mut HashSet<Code<'a>>) -> Vec<Code<'a>> {
    // russh
    let mut found = Vec::new();
    for (ty, method) in method_of(cx, "check_server_key") {
        let uses = uses(cx, ty);
        if uses.is_empty() || uses.iter().any(|&code| !is_wanted(cx, code, known)) {
            found.push(method);
        }
    }
    // ssh2 leaves the check to you. A method with one of these names in a file without ssh2
    // is about something else.
    const KEY_CHECKS: &[&str] = &["host_key", "host_key_hash", "known_hosts"];
    let with_ssh2 = cx.files().filter(|file| !file.uses_of("ssh2").is_empty());
    let with_ssh2: Vec<_> = with_ssh2.collect();
    let calls = |name: &str| {
        let calls = with_ssh2.iter().flat_map(|file| file.method_calls(name));
        calls.collect::<Vec<_>>()
    };
    if KEY_CHECKS.iter().all(|name| calls(name).is_empty()) {
        found.extend(calls("handshake"));
    }
    found
}

/// Every type where a method with this name says yes to everything, and that method.
fn method_of<'a>(cx: &ProjectCx<'a>, name: &str) -> Vec<(&'a str, Code<'a>)> {
    let methods = cx.functions().into_iter();
    let methods = methods.filter(|method| method.name() == name && says_yes(*method));
    let with_type = methods.filter_map(|method| Some((method.self_type()?.name(), method)));
    with_type.collect()
}

/// Where a value of a type is made, outside its own methods.
fn uses<'a>(cx: &ProjectCx<'a>, ty: &str) -> Vec<Code<'a>> {
    let is_own = |code: Code| code.self_type().is_some_and(|own| own.name() == ty);
    let is_it = |code: Code| match code.kind() {
        Kind::New { ty: made, .. } => code.at(*made).name() == ty,
        Kind::Path { segments, .. } => segments.iter().any(|&part| code.text_of(part) == ty),
        _ => false,
    };
    cx.find(|code| is_it(code) && !is_own(code))
}

/// Whether a function or closure says yes to everything. It may only write to a log first.
fn says_yes(mut code: Code) -> bool {
    loop {
        let inside = match code.kind() {
            Kind::Function {
                body: Some(body), ..
            }
            | Kind::Closure { body, .. }
            | Kind::Async { body }
            | Kind::Return { value: Some(body) } => *body,
            Kind::Block { body, value, .. } => {
                let mut lines: Vec<_> = body.iter().chain(value).collect();
                let last = lines.pop();
                let does_nothing = |line: &&NodeId| does_nothing(code.at(**line));
                match last {
                    Some(&last) if lines.iter().all(does_nothing) => last,
                    _ => return false,
                }
            }
            // `Box::pin(async { Ok(true) })`
            Kind::Call { args, .. }
                if args.len() == 1 && ["pin", "ready"].contains(&code.name()) =>
            {
                args[0]
            }
            _ => return is_yes(code.text()),
        };
        code = code.at(inside);
    }
}

/// Whether a line does not matter for the answer, such as `let _ = key;` or `info!(..)`.
fn does_nothing(line: Code) -> bool {
    const LOGS: &[&str] = &[
        "debug", "eprintln", "error", "info", "log", "println", "trace", "warn",
    ];
    match line.kind() {
        Kind::Macro { .. } => LOGS.contains(&line.name()),
        Kind::Let {
            pattern,
            value: Some(value),
            ..
        } => {
            let is_name = matches!(line.at(*value).kind(), Kind::Path { .. });
            is_name && line.at(*pattern).text() == "_"
        }
        _ => false,
    }
}

/// Whether a check that gives this back lets everything through.
fn is_yes(value: &str) -> bool {
    const YES: &[&str] = &[
        "Ok(())",
        "Ok((self,true))",
        "Ok(true)",
        "self.finished_bool(true)",
        "true",
    ];
    let text: String = value.split_whitespace().collect();
    let ends = |end: &str| text.starts_with("Ok(") && text.ends_with(end);
    YES.contains(&&*text)
        || ends("ServerCertVerified::assertion())")
        || ends("CertificateCheckStatus::CertificateOk)")
}

/// Whether somebody who runs or uses the program asked for it, as in `if insecure { .. }`.
/// For a function called `insecure_client`, whoever uses it did. If so, it goes into `known`,
/// so that nobody has to look for its uses again.
fn is_wanted<'a>(cx: &ProjectCx<'a>, code: Code<'a>, known: &mut HashSet<Code<'a>>) -> bool {
    let mut functions = HashSet::new();
    let mut to_do = vec![code];
    while let Some(code) = to_do.pop() {
        if is_wanted_here(code) {
            continue;
        }
        let function = code.function();
        let Some(function) = function.filter(|function| says(function.name(), WANTED)) else {
            return false;
        };
        if !known.contains(&function) && functions.insert(function) {
            to_do.extend(uses_of_function(cx, function));
        }
    }
    known.extend(functions);
    true
}

/// Every place that calls a function or passes it on. If we cannot tell which one a name
/// means, it counts.
fn uses_of_function<'a>(cx: &ProjectCx<'a>, function: Code<'a>) -> Vec<Code<'a>> {
    cx.find(|code| {
        let is_use = code.name() == function.name()
            && match code.kind() {
                Kind::MethodCall { .. } => true,
                Kind::Path { .. } => code.created_by().is_none(),
                _ => false,
            };
        is_use && !code.is_test() && {
            let targets = code.targets();
            targets.is_empty() || targets.contains(&function)
        }
    })
}

/// Whether a condition around this code, or one before it, says so.
fn is_wanted_here(code: Code) -> bool {
    let mut last = code;
    for around in code.around() {
        let is_for = match around.kind() {
            Kind::If { condition, .. } => {
                let condition = around.at(*condition);
                condition != last && says_wanted(condition.text())
            }
            Kind::Arm { pattern, guard, .. } => {
                let on = around.parent().and_then(|code| match code.kind() {
                    Kind::Match { on, .. } => Some(code.at(*on)),
                    _ => None,
                });
                let guard = guard.map(|guard| around.at(guard));
                let parts = [Some(around.at(*pattern)), guard, on].into_iter().flatten();
                parts.into_iter().any(|part| says_wanted(part.text()))
            }
            // `if !insecure { return client; }` before it. Without the `!`, it is the other
            // way around.
            Kind::Block { body, .. } => {
                let before = body.iter().map(|&line| around.at(line));
                let mut before = before.take_while(|&line| line != last);
                before.any(|line| match line.kind() {
                    Kind::If {
                        condition, then, ..
                    } => {
                        let condition = around.at(*condition).text();
                        let mut then = around.at(*then).inside();
                        condition.starts_with('!')
                            && says_wanted(condition)
                            && then.any(|code| matches!(code.kind(), Kind::Return { .. }))
                    }
                    _ => false,
                })
            }
            _ => false,
        };
        let mut attributes = around.attributes().into_iter();
        if is_for || attributes.any(|a| a.is_named("cfg") && says_wanted(a.text())) {
            return true;
        }
        last = around;
    }
    false
}

fn says_wanted(text: &str) -> bool {
    let is_turned_around = text.contains("not(");
    !is_turned_around && (says(text, WANTED) || (says(text, CHECKS) && says(text, TLS)))
}

fn says(text: &str, words: &[&str]) -> bool {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    let text = letters.collect::<String>().to_lowercase();
    words.iter().any(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    /// Looking through all of it for each call would take hours.
    #[test]
    fn a_very_long_function_is_no_server() {
        let code = |more: &str| {
            format!(
                "fn f() {{ let mut b = SslAcceptor::mozilla_modern(m); {more}
                    b.set_verify(SslVerifyMode::NONE); }}"
            )
        };
        finds(&code(""), 0);
        finds(&code(&"x();".repeat(LONG / 4)), 1);
    }

    #[test]
    fn examples_fit() {
        check(NoCertificateCheck).examples_fit();
    }

    /// A file of your own project.
    fn finds(code: &str, count: usize) {
        check(NoCertificateCheck)
            .file("src/lib.rs", code)
            .finds(count);
    }

    #[test]
    fn libraries_are_known() {
        for code in [
            "reqwest::Client::builder().danger_accept_invalid_certs(true)",
            "reqwest::Client::builder().tls_danger_accept_invalid_hostnames(true)",
            "native_tls::TlsConnector::builder().danger_accept_invalid_hostnames(true).build()",
            "TlsParameters::builder(host).dangerous_accept_invalid_certs(true)",
            "SslOpts::default().with_danger_accept_invalid_certs(true)",
            "SslOpts::default().with_danger_skip_domain_validation(true)",
            "ureq::tls::TlsConfig::builder().disable_verification(true).build()",
            "isahc::tls::TlsConfig::builder().danger_accept_invalid_hosts(true).build()",
            "LdapConnSettings::new().set_no_tls_verify(true)",
            "imap::ClientBuilder::new(host, 993).danger_skip_tls_verify(true)",
            "let mut easy = Easy::new(); easy.ssl_verify_peer(false)?; easy.ssl_verify_host(false)",
            "SslOptionsBuilder::new().enable_server_cert_auth(false).finalize()",
            "Request::get(url).ssl_options(SslOption::DANGER_ACCEPT_INVALID_CERTS | SslOption::DANGER_ACCEPT_INVALID_HOSTS)",
            "TransportBuilder::new(pool).cert_validation(CertificateValidation::None).build()",
            "let mut b = SslConnector::builder(SslMethod::tls())?; b.set_verify(SslVerifyMode::NONE)",
            "let mut b = SslConnector::builder(SslMethod::tls())?; b.set_verify_callback(SslVerifyMode::PEER, |_, _| true)",
            "connector.configure()?.set_verify_hostname(false)",
            "let mut config = kube::Config::infer().await?; config.accept_invalid_certs = true",
            "TlsOptions::builder().allow_invalid_certificates(true).build()",
            "TlsOptions { allow_invalid_certificates: Some(true), ..Default::default() }",
            "ConnectionAddr::TcpTls { host, port, insecure: true, tls_params: None }",
            "addr.set_danger_accept_invalid_hostnames(true)",
            "Pulsar::builder(url, executor).with_allow_insecure_connection(true)",
            "Pulsar::builder(url, executor).with_tls_hostname_verification_enabled(false)",
            "ClusterClientBuilder::new(nodes).tls(TlsMode::Insecure).build()",
            "ClientConfig::new().set(\"enable.ssl.certificate.verification\", \"false\")",
            "SessionBuilder::default().known_hosts_check(KnownHosts::Accept)",
            "Client::connect((host, 22), user, auth, ServerCheckMethod::NoCheck).await",
            "Client::connect_with_config((host, 22), user, auth, ServerCheckMethod::NoCheck, c).await",
        ] {
            finds(&format!("async fn f() {{ {code}; }}"), 1);
        }
        for (library, code) in [
            (
                "git2",
                "c.certificate_check(|_, _| Ok(CertificateCheckStatus::CertificateOk))",
            ),
            (
                "openssl",
                "connector.configure()?.verify_hostname(false).connect(host, tcp)",
            ),
            ("schannel", "builder.verify_callback(|_| Ok(()))"),
            ("tiberius", "config.trust_cert()"),
        ] {
            let code = format!("fn f() {{ {code}; }}");
            finds(&format!("use {library}::Config; {code}"), 1);
            finds(&code, 0);
        }
    }

    #[test]
    fn a_callback_can_be_a_function() {
        let code = |body: &str| {
            format!(
                "fn is_fine(_: bool, x: &mut X509StoreContextRef) -> bool {{ {body} }}
                fn f() {{ b.set_verify_callback(SslVerifyMode::PEER, is_fine); }}"
            )
        };
        finds(&code("true"), 1);
        finds(&code("known(x)"), 0);
        // It gives back something else, or nothing that we can see.
        finds("fn f() { b.set_verify_callback(|_, _| epoch::pin()); }", 0);
        finds("fn f() { menu.set_verify_callback(true); }", 0);
    }

    #[test]
    fn a_check_that_is_on_is_left_alone() {
        for code in [
            "reqwest::Client::builder().danger_accept_invalid_certs(false)",
            "easy.ssl_verify_peer(true)",
            "b.set_verify(SslVerifyMode::PEER)",
            // On a server, this is about the certificates of visitors.
            "let mut b = SslAcceptor::mozilla_modern(SslMethod::tls())?; b.set_verify(SslVerifyMode::NONE)",
            "let mut b = SslAcceptor::mozilla_modern(SslMethod::tls())?; b.set_verify_callback(SslVerifyMode::PEER, |_, _| true)",
            "git2::RemoteCallbacks::new().certificate_check(|_, _| Ok(CertificateCheckStatus::CertificatePassthrough))",
            "git2::RemoteCallbacks::new().certificate_check(|cert, _| { if cert != KNOWN { return Err(e()); } Ok(CertificateCheckStatus::CertificateOk) })",
            "SessionBuilder::default().known_hosts_check(KnownHosts::Add)",
            "ClientConfig::new().set(\"enable.ssl.certificate.verification\", \"true\")",
            "Options { insecure: true }",
            "let Config { accept_invalid_certs: true, .. } = config else { return }",
        ] {
            finds(&format!("async fn f() {{ {code}; }}"), 0);
        }
        // Your own type, which can do anything with it.
        finds(
            "struct O { verify_hostname: bool } fn f() { O { verify_hostname: false }; }",
            0,
        );
        // This one only waits for others too.
        let both =
            "SslConnector::builder(SslMethod::tls())?.set_verify(SslVerifyMode::NONE); x.accept()";
        finds(&format!("fn f() {{ {both}; }}"), 1);
    }

    #[test]
    fn a_value_can_be_the_wrong_way_around() {
        for code in [
            "config.set_verify_hostname(accept_invalid_hostnames)",
            "config.set_verify_hostname(*accept_invalid_hostnames)",
            "config.set_verify_hostname(!self.verify_hostname)",
            "easy.ssl_verify_peer(c.insecure)",
            "easy.ssl_verify_peer(!c.verify_tls())",
            "b.danger_accept_invalid_certs(verify_tls)",
            "b.danger_accept_invalid_certs(c.tls_verify)",
            "b.danger_accept_invalid_certs(!c.skip_verify)",
            "easy.ssl_verify_peer(c.insecure_skip_verify)",
            "easy.ssl_verify_peer(c.allow_self_signed)",
            "b.danger_accept_invalid_certs(!insecure)",
            "b.danger_accept_invalid_certs(c.verify.unwrap_or(true))",
            "config.accept_invalid_certs = c.strict_ssl",
            "config.accept_invalid_certs = _verify_tls",
            "TlsOptions { allow_invalid_certificates: Some(verify), ..Default::default() }",
        ] {
            finds(&format!("fn f(c: &C) {{ {code}; }}"), 1);
        }
        for code in [
            "config.set_verify_hostname(!accept_invalid_hostnames)",
            "config.set_verify_hostname(!*accept_invalid_hostnames)",
            "config.set_verify_hostname(self.verify_hostname)",
            "easy.ssl_verify_peer(!c.insecure)",
            "easy.ssl_verify_peer(!c.skip_verify)",
            "easy.ssl_verify_peer(!c.no_verify)",
            "b.danger_accept_invalid_certs(!verify_tls)",
            "b.danger_accept_invalid_certs(c.accept_invalid_certs)",
            "b.danger_accept_invalid_certs(c.ignore_invalid_certs)",
            "b.danger_accept_invalid_certs(c.skip_tls_verification)",
            "config.accept_invalid_certs = !c.strict_ssl",
            "TlsOptions { allow_invalid_certificates: Some(!verify), ..Default::default() }",
            // These names do not say which way around they are.
            "b.danger_accept_invalid_certs(c.tls)",
            "b.danger_accept_invalid_certs(!c.no_insecure)",
            "b.danger_accept_invalid_certs(!c.reject_unknown)",
            "b.danger_accept_invalid_certs(c.never_verify)",
            "b.danger_accept_invalid_certs(c.lax_verification)",
            "b.danger_accept_invalid_certs(c.verify_none)",
            "b.danger_accept_invalid_certs(c.non_strict)",
            "b.danger_accept_invalid_certs(c.verify == Verify::Off)",
        ] {
            finds(&format!("fn f(c: &C) {{ {code}; }}"), 0);
        }
        let code = "fn f() { c.set_verify_hostname(accept_invalid_hostnames); }";
        let found = check(NoCertificateCheck).file("src/lib.rs", code).run();
        assert!(found[0].message().contains("the wrong way around"));
        assert!(found[0].questions().is_empty());
    }

    #[test]
    fn whoever_runs_the_program_may_turn_it_off() {
        for code in [
            "fn f(c: &C) { b.danger_accept_invalid_certs(c.insecure); }",
            "fn f(c: &C) { if c.insecure { b.danger_accept_invalid_certs(true); } }",
            "fn f(c: &C) { if !c.verify_tls { b.danger_accept_invalid_certs(true); } }",
            "fn f(c: &C) { if c.verify_tls { b.build() } else { b.danger_accept_invalid_certs(true) } }",
            "fn f(c: &C) { if !c.insecure { return b; } b.danger_accept_invalid_certs(true) }",
            "fn f(c: &C) { match c.mode { Mode::SkipVerify => b.danger_accept_invalid_certs(true), _ => b } }",
            "fn f(c: &C) { match c.skip_verify { true => b.danger_accept_invalid_certs(true), _ => b } }",
            "fn f() { if cfg!(debug_assertions) { b.danger_accept_invalid_certs(true); } }",
            "#[cfg(debug_assertions)] fn f() { b.danger_accept_invalid_certs(true); }",
            // The name says it, and so does every caller.
            "pub fn insecure_client() { b.danger_accept_invalid_certs(true); }",
            "fn insecure_client() { b.danger_accept_invalid_certs(true); }
                fn f(c: &C) { if c.insecure { insecure_client() } else { client() } }",
            "#[test] fn f() { b.danger_accept_invalid_certs(true); }",
        ] {
            finds(code, 0);
        }
        for code in [
            "fn f(c: &C) { if c.use_tls { b.danger_accept_invalid_certs(true); } }",
            "fn f(c: &C) { if c.insecure { log(); } b.danger_accept_invalid_certs(true); }",
            "fn insecure_client() { b.danger_accept_invalid_certs(true); } fn f() { insecure_client(); }",
            // That is about something else.
            "async fn verify_user() { b.danger_accept_invalid_certs(true); }",
            "fn f(user: &User) { if user.is_verified { b.danger_accept_invalid_certs(true); } }",
            "fn f(c: &C) { if log.is_debug() { return; } b.danger_accept_invalid_certs(true); }",
            // The wrong way around.
            "fn f(c: &C) { if c.insecure { return x; } b.danger_accept_invalid_certs(true) }",
            "#[cfg(not(debug_assertions))] fn f() { b.danger_accept_invalid_certs(true); }",
            // Somebody else uses it, but not with a plain call.
            "fn insecure_client() { b.danger_accept_invalid_certs(true); }
                static CLIENT: LazyLock<Client> = LazyLock::new(insecure_client);",
            "impl S { fn insecure_client(&self) { b.danger_accept_invalid_certs(true); } }
                fn f() { let s = make(); s.insecure_client(); }",
        ] {
            finds(code, 1);
        }
    }

    /// A verifier of rustls with this body, and code that uses it.
    fn verifier(body: &str, using: &str) -> String {
        format!(
            "struct Any; impl ServerCertVerifier for Any {{
                fn verify_server_cert(&self, cert: &CertificateDer<'_>, chain: &[CertificateDer<'_>],
                    name: &ServerName<'_>, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {{ {body} }} }}
            {using}"
        )
    }

    #[test]
    fn verifiers_of_rustls() {
        const YES: &str = "Ok(ServerCertVerified::assertion())";
        const USE: &str =
            "fn f() { b.dangerous().with_custom_certificate_verifier(Arc::new(Any)); }";
        finds(&verifier(YES, USE), 1);
        finds(&verifier(&format!("warn!(\"no check\"); {YES}"), USE), 1);
        finds(
            &verifier(YES, "fn f(c: &C) { if c.insecure { set(Arc::new(Any)); } }"),
            0,
        );
        // In a library, whoever uses it decides.
        finds(&verifier(YES, ""), 0);
        for body in [
            "self.inner.verify_server_cert(cert, chain, name, ocsp, now)",
            "if cert != self.known { return Err(Error::General(\"other\".into())); } Ok(ServerCertVerified::assertion())",
            "self.inner.verify(cert)?; Ok(ServerCertVerified::assertion())",
            // Somebody may look at it later.
            "self.seen.lock().unwrap().push(cert.clone()); Ok(ServerCertVerified::assertion())",
        ] {
            finds(&verifier(body, USE), 0);
        }
    }

    #[test]
    fn keys_of_ssh_servers() {
        let russh = |body: &str| {
            let method = "async fn check_server_key(&mut self, key: &PublicKey) -> Result<bool, Self::Error>";
            format!(
                "struct Ssh; impl client::Handler for Ssh {{ {method} {{ {body} }} }} fn f() {{ connect(Ssh); }}"
            )
        };
        finds(&russh("Ok(true)"), 1);
        finds(&russh("info!(\"{}\", key.fingerprint()); Ok(true)"), 1);
        finds(&russh("let _ = key; Ok(true)"), 1);
        finds(&russh("Ok(false)"), 0);
        finds(&russh("Ok(key == &self.known)"), 0);
        finds(
            &russh("russh_keys::check_known_hosts(host, 22, key).map_err(Error::from)"),
            0,
        );

        let ssh2 = |rest: &str| {
            format!(
                "use ssh2::Session; fn f() {{ let mut s = Session::new()?; s.handshake()?; {rest} }}"
            )
        };
        finds(&ssh2("s.userauth_agent(\"me\")"), 1);
        finds(
            &ssh2("let known = s.known_hosts()?; check(known, s.host_key())"),
            0,
        );
        // Something else with that name.
        check(NoCertificateCheck)
            .file("src/lib.rs", &ssh2(""))
            .file(
                "src/cache.rs",
                "fn f(cache: &Cache) { cache.known_hosts(); }",
            )
            .finds(1);
        // Of a websocket.
        finds("fn f() { s.handshake()?; }", 0);
    }

    /// It looked through all files again for each of these lines, which took minutes.
    #[test]
    fn many_options_are_not_slow() {
        let calls = "c.verify_hostname(false); c.verify_hostname(!verify); ".repeat(5_000);
        let code = format!("use openssl::ssl; fn f() {{ {calls} }}");
        let found = check(NoCertificateCheck).file("src/lib.rs", &code).run();
        assert!(found.len() > 1);
    }
}
