//! A chapter's elements, for what goes by them: which text is a note, and what a picture is beside.

use crate::style::OPS;
use blitz_dom::{BaseDocument, LocalName, Namespace, NodeId, QualName, node::NodeData};
use blitz_html::HtmlDocument;

/// A chapter's elements.
#[derive(Clone, Copy)]
pub struct Dom<'a>(pub &'a BaseDocument);

impl<'a> Dom<'a> {
    pub fn tag(self, n: NodeId) -> &'a str {
        self.0.get_node(n).and_then(|n| n.element_data()).map_or("", |e| &e.name.local)
    }

    pub fn is(self, n: NodeId, tags: &[&str]) -> bool {
        tags.contains(&self.tag(n))
    }

    /// An attribute; one with a prefix is found with it, however the chapter was read.
    pub fn attr(self, n: NodeId, name: &str) -> Option<&'a str> {
        let e = self.0.get_node(n)?.element_data()?;
        let bare = name.strip_prefix("epub:");
        e.attrs().iter().find(|a| *a.name.local == *name || *a.name.ns == *OPS && bare == Some(&*a.name.local)).map(|a| &*a.value)
    }

    /// Whether an attribute that lists words has one of these.
    pub fn has(self, n: NodeId, name: &str, words: &[&str]) -> bool {
        self.attr(n, name).is_some_and(|v| v.split_whitespace().any(|w| words.contains(&w)))
    }

    /// Whether the book says so of it, in either of the ways it can.
    pub fn declared(self, n: NodeId, types: &[&str]) -> bool {
        self.has(n, "epub:type", types) || types.iter().any(|t| self.has(n, "role", &[&format!("doc-{t}")]))
    }

    pub fn text(self, n: NodeId) -> String {
        self.texts(n).into_iter().map(|t| t.1).collect()
    }

    pub fn nodes(self, n: NodeId) -> &'a [NodeId] {
        self.0.get_node(n).map_or(&[], |n| &n.children)
    }

    pub fn children(self, n: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + 'a {
        self.nodes(n).iter().copied().filter(move |&c| !self.tag(c).is_empty())
    }

    pub fn parent(self, n: NodeId) -> Option<NodeId> {
        self.0.get_node(n)?.parent.filter(|&p| !self.tag(p).is_empty())
    }

    /// Where it is among its parent's nodes.
    pub fn place(self, n: NodeId) -> Option<(NodeId, usize)> {
        let parent = self.parent(n)?;
        Some((parent, self.nodes(parent).iter().position(|&c| c == n)?))
    }

    /// The elements after it, in the same parent.
    pub fn following(self, n: NodeId) -> impl Iterator<Item = NodeId> + 'a {
        let (nodes, from) = self.place(n).map_or((&[][..], 0), |(p, i)| (self.nodes(p), i + 1));
        nodes[from..].iter().copied().filter(move |&c| !self.tag(c).is_empty())
    }

    /// It and the elements it is in, from the inside out.
    pub fn up(self, n: NodeId) -> impl Iterator<Item = NodeId> + 'a {
        std::iter::successors(Some(n), move |&n| self.parent(n))
    }

    /// The elements in it, in reading order.
    pub fn inside(self, n: NodeId) -> Vec<NodeId> {
        let (mut out, mut stack) = (Vec::new(), vec![n]);
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.children(n).rev());
        }
        out.split_off(1)
    }

    /// The text nodes in it, in reading order.
    pub fn texts(self, n: NodeId) -> Vec<(NodeId, &'a str)> {
        let (mut out, mut stack) = (Vec::new(), vec![n]);
        while let Some(n) = stack.pop() {
            if let Some(NodeData::Text(t)) = self.0.get_node(n).map(|n| &n.data) {
                out.push((n, &*t.content));
            }
            stack.extend(self.nodes(n).iter().rev().filter(|&&n| self.attr(n, crate::marked::INERT).is_none()));
        }
        out
    }

    pub fn links(self, n: NodeId) -> Vec<NodeId> {
        self.inside(n).into_iter().filter(|&a| self.tag(a) == "a" && self.attr(a, "href").is_some()).collect()
    }
}

pub fn set(doc: &mut HtmlDocument, n: NodeId, name: &str, value: &str) {
    let name = QualName::new(None, Namespace::default(), LocalName::from(name));
    doc.mutate().set_attribute(n, name, value);
}
