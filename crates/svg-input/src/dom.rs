//! A small mutable element tree.
//!
//! Ink/Stitch freely mutates the lxml document while it works (legacy
//! parameter updates, resolving `<use>` clones by copying subtrees next to
//! the clone, ...). To port that behaviour faithfully the loader keeps the
//! document in this arena instead of a read-only parser tree.

use crate::SvgError;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::NsReader;

pub const SVG_NS: &str = "http://www.w3.org/2000/svg";
pub const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";
pub const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
pub const INKSTITCH_NS: &str = "http://inkstitch.org/namespace";

pub type NodeId = usize;

#[derive(Clone, Debug)]
pub struct Attr {
    /// Namespace URI, empty for un-prefixed attributes.
    pub ns: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub ns: String,
    pub tag: String,
    pub attrs: Vec<Attr>,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// Concatenated character data directly inside the element.
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Dom {
    pub nodes: Vec<Node>,
    pub root: NodeId,
}

fn ns_string(r: &ResolveResult) -> String {
    match r {
        ResolveResult::Bound(ns) => String::from_utf8_lossy(ns.as_ref()).into_owned(),
        _ => String::new(),
    }
}

impl Dom {
    pub fn parse(text: &str) -> Result<Dom, SvgError> {
        let mut reader = NsReader::from_str(text);
        let mut dom = Dom::default();
        let mut stack: Vec<NodeId> = Vec::new();
        let mut have_root = false;
        let xml_err = |e: &dyn std::fmt::Display| SvgError::Xml(e.to_string());
        loop {
            let (res, event) = reader.read_resolved_event().map_err(|e| xml_err(&e))?;
            let elem_ns = ns_string(&res);
            match event {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let is_empty = matches!(event, Event::Empty(_));
                    let mut node = Node {
                        ns: elem_ns,
                        tag: String::from_utf8_lossy(e.local_name().as_ref()).into_owned(),
                        parent: stack.last().copied(),
                        ..Default::default()
                    };
                    if node.ns.is_empty() {
                        // Documents without a default namespace: be lenient
                        // and treat bare element names as SVG.
                        node.ns = SVG_NS.to_string();
                    }
                    let mut attrs = e.attributes();
                    attrs.with_checks(false);
                    for a in attrs {
                        let a = a.map_err(|e| xml_err(&e))?;
                        if a.key.as_namespace_binding().is_some() {
                            continue;
                        }
                        let (ares, local) = reader.resolver().resolve_attribute(a.key);
                        #[allow(deprecated)]
                        let unescaped = a.unescape_value();
                        let value = match unescaped {
                            Ok(v) => v.into_owned(),
                            Err(_) => String::from_utf8_lossy(&a.value).into_owned(),
                        };
                        node.attrs.push(Attr { ns: ns_string(&ares), name: String::from_utf8_lossy(local.as_ref()).into_owned(), value });
                    }
                    let id = dom.nodes.len();
                    if let Some(&p) = stack.last() {
                        dom.nodes[p].children.push(id);
                    } else {
                        if have_root {
                            return Err(SvgError::Xml("more than one root element".into()));
                        }
                        dom.root = id;
                        have_root = true;
                    }
                    dom.nodes.push(node);
                    if !is_empty {
                        stack.push(id);
                    }
                }
                Event::End(_) => {
                    stack.pop();
                }
                Event::Text(t) => {
                    if let Some(&cur) = stack.last() {
                        let s = t.decode().map_err(|e| xml_err(&e))?;
                        dom.nodes[cur].text.push_str(&s);
                    }
                }
                Event::CData(t) => {
                    if let Some(&cur) = stack.last() {
                        let s = t.decode().map_err(|e| xml_err(&e))?;
                        dom.nodes[cur].text.push_str(&s);
                    }
                }
                Event::GeneralRef(r) => {
                    if let Some(&cur) = stack.last() {
                        if let Ok(Some(ch)) = r.resolve_char_ref() {
                            dom.nodes[cur].text.push(ch);
                        } else {
                            let name = r.decode().map_err(|e| xml_err(&e))?;
                            let ch = match name.as_ref() {
                                "amp" => "&",
                                "lt" => "<",
                                "gt" => ">",
                                "quot" => "\"",
                                "apos" => "'",
                                _ => "",
                            };
                            dom.nodes[cur].text.push_str(ch);
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if !have_root {
            return Err(SvgError::Xml("no root element".into()));
        }
        Ok(dom)
    }

    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    /// Attribute by namespace URI and local name.
    pub fn attr_ns(&self, id: NodeId, ns: &str, name: &str) -> Option<&str> {
        self.nodes[id].attrs.iter().find(|a| a.name == name && a.ns == ns).map(|a| a.value.as_str())
    }

    /// Un-prefixed attribute.
    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.attr_ns(id, "", name)
    }

    pub fn set_attr_ns(&mut self, id: NodeId, ns: &str, name: &str, value: impl Into<String>) {
        let value = value.into();
        let node = &mut self.nodes[id];
        match node.attrs.iter_mut().find(|a| a.name == name && a.ns == ns) {
            Some(a) => a.value = value,
            None => node.attrs.push(Attr { ns: ns.to_string(), name: name.to_string(), value }),
        }
    }

    pub fn remove_attr_ns(&mut self, id: NodeId, ns: &str, name: &str) {
        self.nodes[id].attrs.retain(|a| !(a.name == name && a.ns == ns));
    }

    /// Is this the SVG element `name`?
    #[inline]
    pub fn is(&self, id: NodeId, name: &str) -> bool {
        let n = &self.nodes[id];
        n.tag == name && n.ns == SVG_NS
    }

    #[inline]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id].parent
    }

    #[inline]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id].children
    }

    /// Descendants in document order, excluding `id` itself.
    pub fn descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.nodes[id].children.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.nodes[n].children.iter().rev().copied());
        }
        out
    }

    /// `id` followed by its descendants in document order.
    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = vec![id];
        out.extend(self.descendants(id));
        out
    }

    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.nodes[id].parent, move |&n| self.nodes[n].parent)
    }

    /// Create a detached copy of `src` without its children.
    pub fn copy_no_children(&mut self, src: NodeId) -> NodeId {
        let n = &self.nodes[src];
        let copy = Node { ns: n.ns.clone(), tag: n.tag.clone(), attrs: n.attrs.clone(), parent: None, children: Vec::new(), text: n.text.clone() };
        self.nodes.push(copy);
        self.nodes.len() - 1
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.detach(child);
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.push(child);
    }

    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) {
        self.detach(child);
        self.nodes[child].parent = Some(parent);
        let index = index.min(self.nodes[parent].children.len());
        self.nodes[parent].children.insert(index, child);
    }

    pub fn detach(&mut self, child: NodeId) {
        if let Some(p) = self.nodes[child].parent.take() {
            self.nodes[p].children.retain(|&c| c != child);
        }
    }

    /// Replace `old` by `new` at the same position under `old`'s parent.
    pub fn replace(&mut self, old: NodeId, new: NodeId) {
        self.detach(new);
        if let Some(p) = self.nodes[old].parent {
            if let Some(pos) = self.nodes[p].children.iter().position(|&c| c == old) {
                self.nodes[p].children[pos] = new;
                self.nodes[new].parent = Some(p);
                self.nodes[old].parent = None;
            }
        }
    }
}
