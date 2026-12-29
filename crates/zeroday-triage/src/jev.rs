use std::time::Duration;

use serde_json::Value;

use crate::{Cost, Failure, Judge, Reply, Request};

/// How often one request is tried.
const TRIES: u32 = 4;

/// Asks Jev over the internet.
pub struct Jev {
    agent: ureq::Agent,
    url: String,
    key: String,
    /// How long to wait before the second try. Doubles each time.
    pause: Duration,
}

impl Jev {
    /// Where OpenRouter, a service that sells access to many models, has Jev.
    pub const URL: &str = "https://openrouter.ai/api/v1/systemone";

    /// The version our limits were tested with.
    pub const MODEL: &str = "typesafe/jev-1.16";

    /// Prepares to ask. `key` is the API key.
    ///
    /// # Errors
    ///
    /// If the address is not safe, because everybody on the way could read the
    /// key.
    pub fn new(url: &str, key: &str) -> Result<Self, String> {
        let is_local = ["http://127.0.0.1:", "http://localhost:"]
            .iter()
            .any(|start| url.starts_with(start) && !url.contains('@'));
        if !url.starts_with("https://") && !is_local {
            return Err("ZERODAY_API_URL has to start with https://".to_owned());
        }
        let mut config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            // Another address must not get the key or the code.
            .max_redirects(0);
        if is_local {
            // A proxy would see the key.
            config = config.proxy(None);
        }
        Ok(Jev {
            agent: config.build().into(),
            url: url.to_owned(),
            key: key.trim().to_owned(),
            pause: Duration::from_secs(1),
        })
    }

    /// Sends a request once. The error says if it makes sense to try again.
    fn try_once(&self, request: &Request) -> Result<Reply, (Failure, bool)> {
        let failed = |what: String, is_final, again| (Failure { what, is_final }, again);
        let mut response = self
            .agent
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.key))
            .content_type("application/json")
            .send(request.to_json())
            .map_err(|error| failed(format!("cannot reach the AI model: {error}"), false, true))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string();
        match status {
            200 => {
                let text = text.map_err(|e| failed(format!("cut off answer: {e}"), false, true))?;
                read_reply(&text, request).map_err(|what| failed(what, false, false))
            }
            401 | 403 => Err(failed("the API key was refused".to_owned(), true, false)),
            402 => Err(failed(
                "the API key has no credit left".to_owned(),
                true,
                false,
            )),
            404 => Err(failed("there is no such AI model".to_owned(), true, false)),
            408 | 429 | 500.. => Err(failed(format!("the AI model said {status}"), false, true)),
            _ => Err(failed(format!("the AI model said {status}"), false, false)),
        }
    }
}

impl Judge for Jev {
    fn ask(&self, request: &Request) -> Result<Reply, Failure> {
        let mut pause = self.pause;
        for _ in 1..TRIES {
            match self.try_once(request) {
                Err((_, true)) => std::thread::sleep(pause),
                Err((failure, false)) => return Err(failure),
                Ok(reply) => return Ok(reply),
            }
            pause *= 2;
        }
        self.try_once(request).map_err(|(failure, _)| failure)
    }
}

/// Reads an answer such as `{"model": "...", "answers": {"a": {"noul": 0.9}}}`.
/// Anything odd is an error, because a wrong answer could hide a bug.
fn read_reply(text: &str, request: &Request) -> Result<Reply, String> {
    let json: Value = serde_json::from_str(text).map_err(|_| "the answer is not JSON")?;
    // The real name has a date at the end, as in `typesafe/jev-1.16-20261216`.
    let model = json["model"].as_str().unwrap_or_default();
    let is_ours = model
        .strip_prefix(request.model())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    if !is_ours {
        return Err(format!("another model answered: {model:?}"));
    }
    let answers = request
        .names()
        .map(|name| match json["answers"][name]["noul"].as_f64() {
            Some(answer) if (0.0..=1.0).contains(&answer) => Ok((name.to_owned(), answer)),
            _ => Err(format!("there is no answer to {name}")),
        });
    Ok(Reply {
        answers: answers.collect::<Result<_, _>>()?,
        cost: Cost::read(&json["usage"]),
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use zeroday_sdk::Question;

    use super::*;
    use crate::Answers;
    use crate::evidence::Evidence;

    fn request() -> Request {
        let question = Question::new("a", "?", true);
        let evidence = Evidence::of([("matched", "x".to_owned())]);
        Request::new("jev-1", evidence, &[question])
    }

    const GOOD: &str = r#"{"model": "jev-1-2026", "answers": {"a": {"noul": 0.9}},
        "usage": {"input_tokens": 300, "output_tokens": 20, "cost": 0.5}}"#;

    /// Gives each reply once, and returns how many requests came in.
    fn ask(replies: &[(u16, &str)]) -> (Result<Reply, Failure>, usize) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let mut jev = Jev::new(&url, " secret\n").unwrap();
        jev.pause = Duration::from_millis(1);
        server.set_nonblocking(false).unwrap();
        std::thread::scope(|scope| {
            let asked = scope.spawn(move || jev.ask(&request()));
            let mut count = 0;
            for (status, body) in replies {
                let (mut stream, _) = server.accept().unwrap();
                let mut seen = Vec::new();
                let mut buffer = [0; 4096];
                while !seen.ends_with(request().to_json().as_bytes()) {
                    let size = stream.read(&mut buffer).unwrap();
                    seen.extend_from_slice(&buffer[..size]);
                }
                let seen = String::from_utf8(seen).unwrap().to_lowercase();
                assert!(seen.contains("authorization: bearer secret\r\n"), "{seen}");
                count += 1;
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {status} x\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                stream.write_all((head + body).as_bytes()).unwrap();
            }
            (asked.join().unwrap(), count)
        })
    }

    #[test]
    fn reads_an_answer() {
        let (reply, _) = ask(&[(200, GOOD)]);
        let reply = reply.unwrap();
        assert_eq!(reply.answers, Answers::from([("a".into(), 0.9)]));
        assert_eq!(
            (reply.cost.tokens, reply.cost.dollars),
            (Some(320), Some(0.5))
        );
    }

    #[test]
    fn tries_again_when_busy() {
        let (answers, count) = ask(&[(429, ""), (503, "x"), (200, GOOD)]);
        assert!(answers.is_ok());
        assert_eq!(count, 3);
    }

    #[test]
    fn gives_up_in_the_end() {
        let (answers, _) = ask(&[(500, ""); TRIES as usize]);
        assert!(!answers.unwrap_err().is_final);
    }

    #[test]
    fn wrong_key_is_final() {
        let (answers, _) = ask(&[(401, "")]);
        assert!(answers.unwrap_err().is_final);
    }

    #[test]
    fn every_reply_means_the_same_each_time() {
        for (status, tries, is_final) in [
            (302, 1, false),
            (400, 1, false),
            (402, 1, true),
            (403, 1, true),
            (404, 1, true),
            (408, 4, false),
        ] {
            let replies = vec![(status, "x"); tries];
            let (answers, _) = ask(&replies);
            assert_eq!(answers.unwrap_err().is_final, is_final, "{status}");
        }
    }

    #[test]
    fn odd_answers_are_refused() {
        for body in [
            "",
            "{}",
            r#"{"model": "jev-1"}"#,
            r#"{"model": "jev-1", "answers": {"b": {"noul": 0.9}}}"#,
            r#"{"model": "jev-1", "answers": {"a": {"noul": 1.1}}}"#,
            r#"{"model": "jev-1", "answers": {"a": {"noul": "1"}}}"#,
            r#"{"model": "jev-10", "answers": {"a": {"noul": 0.9}}}"#,
            r#"{"model": "other", "answers": {"a": {"noul": 0.9}}}"#,
        ] {
            assert!(read_reply(body, &request()).is_err(), "{body}");
        }
    }

    #[test]
    fn key_only_goes_to_safe_addresses() {
        assert!(Jev::new(Jev::URL, "k").is_ok());
        assert!(Jev::new("http://127.0.0.1:80/", "k").is_ok());
        for url in [
            "http://example.com",
            "http://127.0.0.1:80@evil.com/",
            "http://localhost.evil.com:1/",
            "",
        ] {
            assert!(Jev::new(url, "k").is_err(), "{url}");
        }
    }
}
