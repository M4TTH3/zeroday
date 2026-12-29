//! A small local server that pretends to be Jev and counts questions.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// The key the tests use. It must never show up in a file.
pub const KEY: &str = "test-key-for-the-fake-model";

#[derive(Clone, Default)]
pub struct FakeJev {
    url: String,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// A question, a text that has to be in the request, and the answer. For a question
    /// about a helper, it is the name of that one. For all others, and for the questions
    /// about a route, the answer is no.
    answers: Vec<(&'static str, &'static str, f64)>,
    /// How many requests it still answers, if it goes down.
    left: Option<usize>,
    requests: Vec<Value>,
}

impl FakeJev {
    pub fn start() -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let jev = FakeJev {
            url: format!("http://{}/", server.local_addr().unwrap()),
            state: Arc::default(),
        };
        let worker = jev.clone();
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                worker.reply(stream);
            }
        });
        jev
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Later answers win over earlier ones.
    pub fn answer(&self, question: &'static str, code: &'static str, answer: f64) {
        let mut state = self.state.lock().unwrap();
        state.answers.insert(0, (question, code, answer));
    }

    /// Answers this many more requests, and then none.
    pub fn go_down_after(&self, requests: usize) {
        self.state.lock().unwrap().left = Some(requests);
    }

    /// Everything that was asked so far.
    pub fn requests(&self) -> Vec<Value> {
        self.state.lock().unwrap().requests.clone()
    }

    fn reply(&self, mut stream: TcpStream) {
        let Some(request) = read_request(&mut stream) else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        state.requests.push(request.clone());
        let (status, body) = match state.left {
            Some(0) => (401, json!({})),
            _ => (200, state.answer_to(&request)),
        };
        state.left = state.left.map(|left| left.saturating_sub(1));
        let body = body.to_string();
        let length = body.len();
        let _ = write!(
            stream,
            "HTTP/1.1 {status} x\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
        );
    }
}

impl State {
    fn answer_to(&self, request: &Value) -> Value {
        let seen = request["state"].to_string();
        let questions = request["questions"].as_object().unwrap().iter();
        let answers: serde_json::Map<String, Value> = questions
            .map(|(name, question)| {
                let text = question["instructions"].as_str().unwrap();
                let is_about_helper = name.starts_with("reads_");
                let fits = |(about, code, _): &&(&str, &str, f64)| {
                    let is_it = match is_about_helper {
                        true => text.contains(&format!("`{about}`")),
                        false => about == name,
                    };
                    is_it && seen.contains(code)
                };
                let known = self.answers.iter().find(fits).map(|(.., answer)| *answer);
                let is_own = is_about_helper || name.starts_with("route_");
                let answer = known.or(is_own.then_some(0.02));
                let answer = answer.unwrap_or_else(|| panic!("no answer to {name}"));
                (name.clone(), json!({ "noul": answer }))
            })
            .collect();
        let model = format!("{}-20260101", request["model"].as_str().unwrap());
        let usage = json!({ "input_tokens": 300, "output_tokens": 20, "cost": 0.0125 });
        json!({ "model": model, "answers": answers, "usage": usage })
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Value> {
    let mut seen = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let size = stream.read(&mut buffer).ok().filter(|&size| size > 0)?;
        seen.extend_from_slice(&buffer[..size]);
        let text = String::from_utf8_lossy(&seen);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        assert!(head.contains(&format!("Bearer {KEY}")), "{head}");
        if let Ok(json) = serde_json::from_str(body) {
            return Some(json);
        }
    }
}
