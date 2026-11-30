//! Tree context over a dump, and grouping of its text nodes into paragraph blocks.
use super::text::{collapse_ws, join_inline};
use super::{AxDump, AxNode};
use std::ops::Range;

pub(super) struct Ctx<'a> {
    pub(super) d: &'a AxDump,
    /// Parent index of every node.
    pub(super) parent: Vec<Option<usize>>,
    /// Exclusive end of every node's subtree.
    pub(super) end: Vec<usize>,
    /// Inside web content, where sibling text runs are inline pieces of one paragraph.
    pub(super) in_web: Vec<bool>,
    pub(super) focus: Option<usize>,
}
impl<'a> Ctx<'a> {
    pub(super) fn new(d: &'a AxDump) -> Self {
        let n = d.nodes.len();
        let mut parent = vec![None; n];
        let mut end = vec![n; n];
        let mut stack: Vec<usize> = Vec::new();
        for (i, node) in d.nodes.iter().enumerate() {
            while let Some(&top) = stack.last() {
                if d.nodes[top].depth >= node.depth {
                    end[top] = i;
                    stack.pop();
                } else {
                    break;
                }
            }
            parent[i] = stack.last().copied();
            stack.push(i);
        }
        let focus = d.nodes.iter().position(|n| n.focused);
        let mut in_web = vec![false; n];
        for i in 0..n {
            in_web[i] = d.nodes[i].role == "AXWebArea" || parent[i].is_some_and(|p| in_web[p]);
        }
        Self {
            d,
            parent,
            end,
            in_web,
            focus,
        }
    }
    pub(super) fn subtree(&self, i: usize) -> Range<usize> {
        i..self.end[i]
    }
    pub(super) fn ancestor_matches(&self, mut i: usize, test: impl Fn(&AxNode) -> bool) -> bool {
        while let Some(p) = self.parent[i] {
            if test(&self.d.nodes[p]) {
                return true;
            }
            i = p;
        }
        false
    }
    /// True for the compose box and anything inside it.
    pub(super) fn editable(&self, i: usize) -> bool {
        let n = &self.d.nodes[i];
        n.is_editable_role() || self.ancestor_matches(i, |a| a.is_editable_role())
    }
    /// Block parent of a text node: the nearest ancestor that is not an inline link.
    pub(super) fn block_parent(&self, i: usize) -> Option<usize> {
        let mut p = self.parent[i];
        while let Some(x) = p {
            if self.d.nodes[x].role == "AXLink" {
                p = self.parent[x];
            } else {
                return Some(x);
            }
        }
        None
    }
    pub(super) fn text_of(&self, i: usize) -> String {
        let own = collapse_ws(&self.d.nodes[i].text);
        if !own.is_empty() {
            return own;
        }
        let parts: Vec<&str> = self
            .subtree(i)
            .filter(|j| *j != i && self.d.nodes[*j].is_text())
            .map(|j| self.d.nodes[j].text.trim())
            .collect();
        collapse_ws(&join_inline(&parts))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Block {
    pub(super) first: usize,
    pub(super) text: String,
}
/// Text blocks over the given node indices: sibling text runs under one non-link parent
/// are one paragraph; headings, text areas and different parents are separate blocks.
pub(super) fn blocks_of(
    ctx: &Ctx,
    nodes: impl Iterator<Item = usize>,
    skip_editable: bool,
    join: bool,
) -> Vec<Block> {
    struct Open {
        key: Option<usize>,
        first: usize,
        parts: Vec<String>,
        joinable: bool,
    }
    let mut out: Vec<Block> = Vec::new();
    let mut open: Option<Open> = None;
    let flush = |open: &mut Option<Open>, out: &mut Vec<Block>| {
        if let Some(o) = open.take() {
            let parts: Vec<&str> = o.parts.iter().map(String::as_str).collect();
            let text = join_inline(&parts);
            if !text.is_empty() {
                out.push(Block {
                    first: o.first,
                    text,
                });
            }
        }
    };
    for i in nodes {
        let n = &ctx.d.nodes[i];
        if !n.is_text() {
            continue;
        }
        if n.text.trim().is_empty() {
            // A line break is a hard paragraph boundary; other blanks are layout only.
            if n.text.contains('\n') {
                flush(&mut open, &mut out);
            }
            continue;
        }
        if skip_editable && ctx.editable(i) {
            flush(&mut open, &mut out);
            continue;
        }
        let key = ctx.block_parent(i);
        let joinable = join && n.role == "AXStaticText" && ctx.in_web[i];
        let same = open
            .as_ref()
            .is_some_and(|o| o.joinable && joinable && o.key == key && key.is_some());
        if !same {
            flush(&mut open, &mut out);
            open = Some(Open {
                key,
                first: i,
                parts: Vec::new(),
                joinable,
            });
        }
        if let Some(o) = open.as_mut() {
            o.parts.push(n.text.clone());
        }
    }
    flush(&mut open, &mut out);
    out
}
