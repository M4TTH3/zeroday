pub struct Node {
    children: Vec<Node>,
    next: Option<Box<Node>>,
}

pub fn visit(node: &Node) {
    check(node); // expect: no-recursion
}

fn check(node: &Node) {
    for child in &node.children {
        visit(child);
    }
}

pub fn factorial(n: u64) -> u64 {
    if n == 0 { 1 } else { n * factorial(n - 1) } // expect: no-recursion
}

impl Node {
    pub fn count(&self) -> usize {
        self.count() // expect: no-recursion
    }
}

/// Calls `clone` on something else, which is not recursion.
impl Clone for Node {
    fn clone(&self) -> Self {
        Node {
            children: self.children.clone(),
            next: self.next.clone(),
        }
    }
}

/// Calls the other one twice, but nothing leads back.
pub fn twice(node: &Node) {
    visit(node);
    visit(node);
}
