use axum::extract::Path;
use axum::extract::ws::WebSocket;

pub struct Node {
    folder: String,
}

impl Node {
    async fn send(&self, name: &str) {
        std::fs::remove_file(format!("{}/{name}", self.folder)); // expect: path-traversal
    }
}

// This `send` is not the one of our `Node`.
pub async fn echo(socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    while let Some(text) = stream.next().await {
        sink.send(text).await;
    }
}

pub async fn delete(Path(name): Path<String>, node: Node) {
    node.send(&name).await;
}
