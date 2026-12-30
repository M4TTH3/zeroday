use zeroday_sdk::{
    Example, Findings, Plugin, ProjectCx, Taint, call, method, parse_to_number, web_request_params,
};

/// Reports a request that the server sends to an address with text from a visitor.
/// The visitor can then make the server talk to machines that only it can reach, or
/// call another part of an API.
///
/// To fix it, only allow a fixed list of values. A value after the `?` can also be
/// escaped, for example with `urlencoding::encode`. That is not enough in other places,
/// because it leaves `..` and the name of a host as they are. If visitors may choose the
/// whole address, make sure that it does not lead into your own network.
pub struct RequestForgery;

const IS_FIXED: &str = "Is every part of the address in `matched` that the user of the program can \
                        choose made safe before the request? Each of these is enough: the function \
                        stops for all but a fixed list of values or hosts, it stops for all but \
                        harmless letters, the text is a number or a hash, it is added with \
                        `path_segments_mut` or escaped after the `?`, or the function looks up the \
                        IP address of the host and stops for a private one. To check only the \
                        start or the end, to check another variable, or to encode a text that can \
                        be `..` is not enough.";

impl Plugin for RequestForgery {
    fn id(&self) -> &'static str {
        "request-forgery"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        let address = Taint::new()
            .source(web_request_params())
            .sink(call("reqwest::Client::get").arg(0))
            .cleaned_by(parse_to_number())
            // These only write what comes after the `?`.
            .cleaned_by(call("serde_urlencoded::to_string"))
            // What it was before is still there.
            .only_passes(method("append_pair").receiver())
            .only_passes(method("clear").receiver())
            .only_passes(call("Url::parse_with_params").arg(0));
        for route in cx.taint(address.names_so_far_are_from_libraries()) {
            out.report_route(&route, "a visitor can change where this request goes")
                .dismiss_if_yes("is_fixed", IS_FIXED);
        }
    }

    fn examples(&self) -> Vec<Example> {
        [bugs(), safe_ones()].into_iter().flatten().collect()
    }
}

fn bugs() -> Vec<Example> {
    let bug = |code| Example::bug("is_fixed", code);
    vec![
        bug(r#"
async fn preview(Query(p): Query<Params>) -> Result<String, Error> {
    Ok(reqwest::get(&p.url).await?.text().await?)
}"#),
        // The visitor can add a parameter, or leave the folder with `../`.
        bug(r#"
async fn image(Query(p): Query<Params>, client: Data<Client>) -> Result<Bytes, Error> {
    let format = p.format.unwrap_or("jpg".to_string());
    let url = format!("{IMAGES}/image/process.{format}?src={}", encode(&p.name));
    Ok(client.get(url).send().await?.bytes().await?)
}"#),
        // `https://api.example.com.evil.com` starts the same.
        bug(r#"
async fn fetch(Query(p): Query<Params>, client: Data<Client>) -> Result<String, Error> {
    if !p.url.starts_with("https://api.example.com") { return Err(Error::BadUrl); }
    Ok(client.get(&p.url).send().await?.text().await?)
}"#),
        // So does the end of `evilexample.com`.
        bug(r#"
async fn fetch(Json(body): Json<Hook>, client: Data<Client>) -> Result<(), Error> {
    let url = Url::parse(&body.url)?;
    if !url.host_str().unwrap_or("").ends_with("example.com") { return Err(Error::BadUrl); }
    client.post(url).json(&body.event).send().await?;
    Ok(())
}"#),
        // `join` with a whole address replaces the first one.
        bug(r#"
async fn page(Path(name): Path<String>, client: Data<Client>) -> Result<String, Error> {
    let url = Url::parse("https://docs.example.com/pages/")?.join(&name)?;
    Ok(client.get(url).send().await?.text().await?)
}"#),
        bug(r#"
async fn status(Path(shop): Path<String>) -> Result<String, Error> {
    let url = format!("https://{shop}.example.com/status");
    Ok(reqwest::get(url).await?.text().await?)
}"#),
        bug(r#"
async fn import(Json(body): Json<Import>) -> Result<String, Error> {
    let url = Url::parse(&body.url)?;
    if url.scheme() != "https" { return Err(Error::BadUrl); }
    Ok(reqwest::get(url).await?.text().await?)
}"#),
        // Only one of the two is escaped.
        bug(r#"
async fn file(Path((repo, name)): Path<(String, String)>) -> Result<Bytes, Error> {
    let url = format!("{FILES}/{repo}/{}", urlencoding::encode(&name));
    Ok(reqwest::get(url).await?.bytes().await?)
}"#),
        // That is still the same host.
        bug(r#"
async fn health(Query(p): Query<Params>, client: Data<Client>) -> Result<String, Error> {
    let url = format!("http://{}/health", urlencoding::encode(&p.host));
    Ok(client.get(url).send().await?.text().await?)
}"#),
        // There are many other names and numbers for the same computer.
        bug(r#"
async fn fetch(Json(body): Json<Hook>, client: Data<Client>) -> Result<(), Error> {
    let url = Url::parse(&body.url)?;
    if matches!(url.host_str(), Some("localhost" | "127.0.0.1")) { return Err(Error::BadUrl); }
    client.post(url).json(&body.event).send().await?;
    Ok(())
}"#),
        // It goes on after the warning.
        bug(r#"
async fn call(Query(p): Query<Params>) -> Result<String, Error> {
    if !HOSTS.contains(&p.host.as_str()) { warn!("unknown host {}", p.host); }
    let url = format!("https://{}/health", p.host);
    Ok(reqwest::get(url).await?.text().await?)
}"#),
    ]
}

fn safe_ones() -> Vec<Example> {
    let safe = |code| Example::safe("is_fixed", code);
    vec![
        safe(
            r#"
async fn image(Query(p): Query<Params>, client: Data<Client>) -> Result<Bytes, Error> {
    if !["jpg", "png", "webp"].iter().any(|f| *f == p.format) { return Err(Error::BadFormat); }
    let url = format!("{IMAGES}/image/process.{}", p.format);
    Ok(client.get(url).send().await?.bytes().await?)
}"#,
        ),
        safe(
            r#"
async fn call(Query(p): Query<Params>) -> Result<String, Error> {
    if !HOSTS.contains(&p.host.as_str()) { return Err(Error::BadHost); }
    let url = format!("https://{}/health", p.host);
    Ok(reqwest::get(url).await?.text().await?)
}"#,
        ),
        safe(
            r#"
async fn search(Query(p): Query<Params>) -> Result<String, Error> {
    let words = utf8_percent_encode(&p.words, NON_ALPHANUMERIC);
    let url = format!("https://api.example.com/search?q={words}");
    Ok(reqwest::get(url).await?.text().await?)
}"#,
        ),
        safe(
            r#"
async fn hook(Json(body): Json<Hook>) -> Result<(), Error> {
    let url = Url::parse(&body.url)?;
    let host = url.host_str().ok_or(Error::BadUrl)?.to_owned();
    let ip = lookup_host((host.as_str(), 443)).await?.next().ok_or(Error::BadUrl)?;
    if is_private(ip.ip()) { return Err(Error::BadUrl); }
    let client = Client::builder().resolve(&host, ip).redirect(Policy::none()).build()?;
    client.post(url).json(&body.event).send().await?;
    Ok(())
}"#,
        ),
        safe(
            r#"
async fn status(Path(region): Path<String>) -> Result<String, Error> {
    let host = match region.to_lowercase().as_str() {
        "eu" | "us" => format!("{region}.example.com"),
        _ => return Err(Error::NotFound),
    };
    Ok(reqwest::get(format!("https://{host}/status")).await?.text().await?)
}"#,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    #[test]
    fn examples_fit() {
        check(RequestForgery).examples_fit();
    }

    /// Counts what is reported for a visitor's `p.url` and `p.id: u64`.
    fn finds(code: &str, count: usize) {
        let code = format!(
            "struct Params {{ url: String, id: u64, ip: IpAddr }}
            static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(make);
            static CELL: OnceLock<reqwest::Client> = OnceLock::new();
            async fn f(Query(p): Query<Params>, s: State<App>, c: &App) {{ {code}; }}
            struct App {{ http: reqwest::Client, agent: ureq::Agent, map: HashMap<String, u8> }}
            fn made() -> Result<reqwest::Client, reqwest::Error> {{ make() }}
            impl App {{ fn client(&self) -> &reqwest::Client {{ &self.http }} }}"
        );
        check(RequestForgery).file("src/lib.rs", &code).finds(count);
    }

    #[test]
    fn clients_are_known() {
        for code in [
            "reqwest::get(&p.url)",
            "reqwest::blocking::get(&p.url)",
            "reqwest::Client::new().get(&p.url).send()",
            "s.http.request(Method::GET, &p.url)",
            "s.agent.post(&p.url).send_empty()",
            "let c = reqwest::Client::builder().timeout(t).build()?; c.get(&p.url)",
            "let c = reqwest::ClientBuilder::new().build().unwrap(); c.head(&p.url)",
            "let c = reqwest_middleware::ClientBuilder::new(a).with(b).build(); c.get(&p.url)",
            "reqwest::Request::new(Method::GET, Url::parse(&p.url)?)",
            "http::Request::builder().method(\"GET\").uri(&p.url).body(b)",
            "ureq::get(&p.url).call()",
            "ureq::request(\"GET\", &p.url)",
            "ureq::agent().get(&p.url).call()",
            "s.agent.request_url(\"GET\", &p.url)",
            "s.client().get(&p.url)",
            "c.client().clone().put(&p.url)",
            "let http = c.client(); http.patch(&p.url)",
            "CLIENT.delete(&p.url)",
            "CELL.get_or_init(make).get(&p.url)",
            "CELL.get().unwrap().get(&p.url)",
            "let c: reqwest::blocking::Client = make(); c.get(&p.url)",
            "let c: reqwest_middleware::ClientWithMiddleware = make(); c.get(&p.url)",
            "isahc::get_async(&p.url)",
            "isahc::Request::get(&p.url).body(())",
            "surf::post(&p.url)",
            "attohttpc::get(&p.url).send()",
            "minreq::get(&p.url).send()",
            "http::Request::get(&p.url).body(b)",
            "hyper::Request::builder().uri(&p.url)",
            "let c = hyper_util::client::legacy::Client::builder(e).build_http(); c.get(p.url.parse()?)",
            "let mut easy = curl::easy::Easy::new(); easy.url(&p.url)",
            "ureq::Agent::config_builder().timeout_global(t).build().new_agent().get(&p.url)",
            "let agent = ureq::builder().timeout(t).build(); agent.get(&p.url)",
            "surf::client().get(&p.url)",
            "isahc::HttpClientBuilder::new().build()?.get(&p.url)",
            "awc::ClientBuilder::new().timeout(t).finish().get(&p.url)",
            "minreq::Request::new(minreq::Method::Get, &p.url)",
            "isahc::Request::builder().method(\"POST\").uri(&p.url).body(())",
            "tonic::transport::Endpoint::new(p.url)",
            "tokio::net::TcpSocket::new_v4()?.connect(p.url.parse()?)",
            "let mut r = http::Request::new(b); *r.uri_mut() = p.url.parse()?",
            "let mut r: reqwest::Request = make(); *r.url_mut() = Url::parse(&p.url)?",
            // The error can be something else, but not the client.
            "s.client().map_err(Error::Http)?.get(&p.url)",
            "made().map_err(Error::Http)?.get(&p.url)",
            "let c = made().ok()?; c.get(&p.url)",
            "made().context(\"no client\")?.get(&p.url)",
            "CELL.get().ok_or(Error::NoClient)?.get(&p.url)",
            "tokio::net::TcpStream::connect(&p.url)",
            "tonic::transport::Channel::from_shared(p.url)",
            // Those of the server itself count too, and `..` leaves the folder.
            "reqwest::get(format!(\"http://{}/a\", p.ip))",
            "reqwest::get(format!(\"http://{}/a\", urlencoding::encode(&p.url)))",
            "let name = urlencoding::encode(&p.url); reqwest::get(format!(\"{URL}/{name}?a={name}\"))",
            "reqwest::get(format!(\"{URL}?a={}\", p.url))",
            "let mut u = Url::parse(&p.url)?; u.query_pairs_mut().append_pair(\"a\", \"b\"); reqwest::get(u)",
            "let mut u = Url::parse(&p.url)?; let u = u.query_pairs_mut().append_pair(\"a\", \"b\").finish().to_string(); reqwest::get(u)",
            "let u = Url::parse(&p.url)?.query_pairs_mut().clear().append_pair(\"a\", \"b\").finish(); reqwest::get(u)",
            "let mut q = urlencoding::encode(&p.url).into_owned(); q.push_str(&p.url); reqwest::get(format!(\"{URL}?a={q}\"))",
            "let mut q = urlencoding::encode(&p.url).into_owned(); q += &p.url; reqwest::get(format!(\"{URL}?a={q}\"))",
            "let q = urlencoding::encode(\"NAME\").replace(\"NAME\", &p.url); reqwest::get(format!(\"{URL}?a={q}\"))",
            "let q = if p.id == 1 { urlencoding::encode(&p.url) } else { p.url }; reqwest::get(format!(\"{URL}?a={q}\"))",
            "tokio_tungstenite::connect_async(&p.url)",
            "awc::Client::default().ws(&p.url)",
        ] {
            finds(code, 1);
        }
    }

    #[test]
    fn only_the_address_counts() {
        for code in [
            "s.http.get(URL).query(&[(\"q\", &p.url)]).send()",
            "s.http.post(URL).body(p.url).send()",
            "s.http.get(URL).header(\"a\", &p.url).send()",
            "s.http.get(format!(\"{URL}/{}\", p.id)).send()",
            "s.http.get(format!(\"{URL}?{}\", serde_urlencoded::to_string(&p)?)).send()",
            "s.http.get(format!(\"{URL}?a={}\", urlencoding::encode(&p.url))).send()",
            "let q: String = urlencoding::encode(&p.url).into_owned(); reqwest::get(format!(\"{URL}?a={q}\"))",
            "let q: String = form_urlencoded::byte_serialize(p.url.as_bytes()).collect(); reqwest::get(format!(\"{URL}?a={q}\"))",
            "let name = urlencoding::encode(&p.url); reqwest::get(format!(\"{URL}?a={name}\"))",
            "let mut u = Url::parse(URL)?; u.query_pairs_mut().append_pair(\"a\", &p.url); reqwest::get(u)",
            "reqwest::get(Url::parse_with_params(URL, &[(\"a\", &p.url)])?)",
            "s.map.get(&p.url)",
            "let r = s.http.get(URL).send().await?; r.headers().get(&p.url)",
            "let r = http::Request::builder().uri(URL); r.headers_ref().get(&p.url)",
            "let r = http::Request::get(URL); r.headers_ref().get(&p.url)",
        ] {
            finds(code, 0);
        }
    }
}
