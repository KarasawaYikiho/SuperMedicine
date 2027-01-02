//! Shared page-tree checks for the reader and the publication audit.
//! The backend's page iterator silently skips absent children and streams.
//! Verify the declared relationships before accepting its page numbers.
use std::collections::HashSet;

use pdf_extract::{Dictionary, Document, Object, ObjectId};

#[cfg(test)]
mod tests;

pub(crate) struct Page<'a> {
    pub id: ObjectId,
    pub resources: Option<&'a Dictionary>,
}

fn page_contents(doc: &Document, page: &Dictionary, active: &dyn Fn() -> bool) -> Option<()> {
    if !page.has(b"Contents") {
        return Some(());
    }
    match page.get_deref(b"Contents", doc).ok()? {
        Object::Null | Object::Stream(_) => {}
        Object::Array(entries) => {
            for entry in entries {
                active().then_some(())?;
                doc.get_object(entry.as_reference().ok()?)
                    .ok()?
                    .as_stream()
                    .ok()?;
            }
        }
        _ => return None,
    }
    Some(())
}

pub(crate) fn pages(doc: &Document, maximum: usize) -> Option<Vec<Page<'_>>> {
    pages_while(doc, maximum, || true)
}

pub(crate) fn pages_while(
    doc: &Document,
    maximum: usize,
    active: impl Fn() -> bool,
) -> Option<Vec<Page<'_>>> {
    let root = doc
        .catalog()
        .ok()?
        .get(b"Pages")
        .ok()?
        .as_reference()
        .ok()?;
    let mut tree = Tree {
        doc,
        seen: HashSet::new(),
        pages: Vec::new(),
        maximum,
        active,
    };
    tree.visit(root, None, None, 0)?;
    // The backend's get_pages enumerates this iterator in order.
    if tree.pages.is_empty()
        || !doc
            .page_iter()
            .take_while(|_| (tree.active)())
            .eq(tree.pages.iter().map(|p| p.id))
        || !(tree.active)()
    {
        return None;
    }
    Some(tree.pages)
}

struct Tree<'a, F> {
    doc: &'a Document,
    seen: HashSet<ObjectId>,
    pages: Vec<Page<'a>>,
    maximum: usize,
    active: F,
}

impl<'a, F: Fn() -> bool> Tree<'a, F> {
    fn visit(
        &mut self,
        id: ObjectId,
        parent: Option<ObjectId>,
        inherited: Option<&'a Dictionary>,
        depth: usize,
    ) -> Option<()> {
        if !(self.active)() || depth > 64 || !self.seen.insert(id) {
            return None;
        }
        let node = self.doc.get_dictionary(id).ok()?;
        match parent {
            Some(expected) if node.get(b"Parent").ok()?.as_reference().ok()? != expected => {
                return None;
            }
            None if node.has(b"Parent") => return None,
            _ => {}
        }
        let resources = if node.has(b"Resources") {
            match node.get_deref(b"Resources", self.doc).ok()? {
                Object::Null => inherited,
                obj => Some(obj.as_dict().ok()?),
            }
        } else {
            inherited
        };
        match node.get_deref(b"Type", self.doc).ok()?.as_name().ok()? {
            b"Pages" => {
                let count =
                    usize::try_from(node.get_deref(b"Count", self.doc).ok()?.as_i64().ok()?)
                        .ok()?;
                let start = self.pages.len();
                if count > self.maximum - start {
                    return None;
                }
                for child in node.get_deref(b"Kids", self.doc).ok()?.as_array().ok()? {
                    self.visit(child.as_reference().ok()?, Some(id), resources, depth + 1)?;
                }
                if self.pages.len() - start != count {
                    return None;
                }
            }
            b"Page" if parent.is_some() && self.pages.len() < self.maximum => {
                page_contents(self.doc, node, &self.active)?;
                self.pages.push(Page { id, resources });
            }
            _ => return None,
        }
        Some(())
    }
}
