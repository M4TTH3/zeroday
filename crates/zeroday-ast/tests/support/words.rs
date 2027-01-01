//! A language that we made up, for core steps that are put together by hand.

use zeroday_ast::steps::Body;
use zeroday_ast::{FileId, Kind, NodeId, Order, Project, Span, Tree, TreeBuilder, name_in_text};

/// A file in a language where each word is a step that can be a call, and the function is all of it.
pub struct Words {
    pub project: Project,
    pub file: FileId,
    pub root: NodeId,
}

impl Words {
    pub fn new(text: &str) -> Self {
        let mut tree = TreeBuilder::default();
        let mut start = 0;
        let words: Vec<NodeId> = text
            .split(' ')
            .map(|word| {
                let span = Span {
                    start,
                    end: start + word.len() as u32,
                };
                start = span.end + 1;
                let segments = vec![span];
                let types = Vec::new();
                let callee = tree.add(Kind::Path { segments, types }, span);
                let args = Vec::new();
                tree.add(Kind::Call { callee, args }, span)
            })
            .collect();
        let span = Span {
            start: 0,
            end: text.len() as u32,
        };
        let body = tree.add(
            Kind::Block {
                label: None,
                body: words,
                value: None,
            },
            span,
        );
        let root = tree.add(Kind::Async { body }, span);
        let other = Span { start: 0, end: 0 };
        let other = tree.add(Kind::File { items: Vec::new() }, other);
        let file = tree.add(
            Kind::File {
                items: vec![root, other],
            },
            span,
        );
        let tree = tree.finish(file, text.to_owned());
        let files = vec![("words".to_owned(), tree)];
        let project = Project::new(files, Vec::new(), zeroday_libraries::known());
        let file = project.files().next().unwrap().0;
        Words {
            project,
            file,
            root,
        }
    }

    pub fn tree(&self) -> &Tree {
        &self.project.file(self.file).tree
    }

    pub fn word(&self, word: &str) -> NodeId {
        let tree = self.tree();
        let mut all = tree.nodes();
        let is_it = |&id: &NodeId| tree.call(id).is_some() && tree.text(tree.node(id).span) == word;
        all.find(is_it).unwrap()
    }

    pub fn text(&self, body: &Body) -> String {
        body.text(self.project.file(self.file))
    }

    /// What runs after what, with only the code of each place.
    pub fn order(&self, body: &Body) -> String {
        let tree = self.tree();
        let text = Order::of_steps(tree, body).text(tree);
        tree.nodes().fold(text, |text, node| {
            let code = tree.text(tree.node(node).span);
            text.replace(&name_in_text(tree, node), &format!("`{code}`"))
        })
    }

    pub fn mistakes(&self, body: &Body) -> Vec<String> {
        body.mistakes(self.project.file(self.file))
    }
}
