//! Document symbols returned by an explicitly requested LSP query. Native
//! counterparts of name/kind, range, selectionRange and children in pinned
//! Code-OSS src/vs/editor/common/languages.ts. No symbol triggers file I/O.
use super::{contains, invalid, range, text_field, ReplyOrigin, Result, MAX_LABEL};
use crate::Range;
use fe_buffer::Document;
use serde_json::Value;
use std::sync::Arc;

const MAX_NODES: usize = 256;
const MAX_DEPTH: u8 = 16;
const MAX_NAME_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: u8,
    pub depth: u8,
    selection: Range,
    origin: Arc<ReplyOrigin>,
}

impl DocumentSymbol {
    pub fn selection(&self) -> Range {
        self.selection
    }

    pub(crate) fn matches_origin(&self, origin: &ReplyOrigin) -> bool {
        self.origin.as_ref() == origin
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocumentSymbolDisplay {
    /// Hierarchical DocumentSymbols are flattened in source-provided preorder.
    /// Legacy SymbolInformation rows have depth zero, never invented children.
    pub items: Vec<DocumentSymbol>,
    pub blocked_external: usize,
    pub invalid_count: usize,
    pub truncated: bool,
}

pub(super) fn parse(value: &Value, origin: &ReplyOrigin, doc: &Document) -> Result<DocumentSymbolDisplay> {
    let mut result = DocumentSymbolDisplay::default();
    if value.is_null() {
        return Ok(result);
    }
    let nodes = value.as_array().ok_or_else(|| invalid("expected document symbol array"))?;
    // At most MAX_DEPTH+1 iterators, independent of fanout. Invalid entries
    // consume the node budget too. Do not allocate a worklist per child.
    let mut stack = vec![nodes.iter()];
    let mut visited = 0;
    let mut name_bytes = 0;
    let binding = Arc::new(origin.clone());
    while !stack.is_empty() {
        let depth = (stack.len() - 1) as u8;
        let Some(node) = stack.last_mut().and_then(Iterator::next) else {
            stack.pop();
            continue;
        };
        if visited == MAX_NODES {
            result.truncated = true;
            break;
        }
        visited += 1;
        let (mut children, mut selected) = (None, None);
        if let Some(location) = node.get("location") {
            // A SymbolInformation is flat and its location must match the
            // shared URI exactly. Never parse a URI into a path.
            if depth == 0 && node.get("children").is_none() && node.get("selectionRange").is_none() {
                if let Some(uri) = location.get("uri").and_then(Value::as_str) {
                    if uri != origin.uri {
                        result.blocked_external += 1;
                        continue;
                    }
                    selected = location.get("range").and_then(|v| range(v, doc));
                }
            }
        } else if let (Some(full), Some(selection)) = (
            node.get("range").and_then(|v| range(v, doc)),
            node.get("selectionRange").and_then(|v| range(v, doc)),
        ) {
            if contains(full, selection.start) && contains(full, selection.end) {
                selected = Some(selection);
                if let Some(value) = node.get("children") {
                    if let Some(array) = value.as_array() {
                        children = Some(array);
                    } else {
                        selected = None;
                    }
                }
            }
        }
        let (Some(selection), Some(kind), Some(name)) = (
            selected,
            node.get("kind").and_then(Value::as_u64).filter(|v| (1..=26).contains(v)),
            text_field(node, "name", MAX_LABEL)
                .filter(|s| !s.trim().is_empty() && !s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))),
        ) else {
            result.invalid_count += 1;
            continue;
        };
        name_bytes += name.len();
        if name_bytes > MAX_NAME_BYTES {
            result.truncated = true;
            break;
        }
        result.items.push(DocumentSymbol { name, kind: kind as u8, depth, selection, origin: binding.clone() });
        if let Some(array) = children.filter(|a| !a.is_empty()) {
            if depth == MAX_DEPTH {
                result.truncated = true;
            } else {
                stack.push(array.iter());
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Position, QueryKind};
    use serde_json::json;
    fn parse_symbols(v: Value) -> DocumentSymbolDisplay {
        parse(&v, &ReplyOrigin { uri:"file:///allowed".into(),version:3,
            position:Position { line:0,character:1 },kind:QueryKind::DocumentSymbol },
            &Document::from("a😀b")).unwrap()
    }
    fn r(start:u8,end:u8)->Value{
        json!({"start":{"line":0,"character":start},"end":{"line":0,"character":end}})
    }
    fn leaf()->Value{
        json!({"name":"label","kind":13,"range":r(0,4),"selectionRange":r(1,3)})
    }

    #[test]
    fn flat_locations_are_local_and_hierarchy_selections_must_fit() {
        let list=parse_symbols(json!([
            {"name":"safe","kind":13,"location":{"uri":"file:///allowed","range":r(1,3)}},
            {"name":"external","kind":13,"location":{"uri":"file:///elsewhere","range":r(1,3)}},
            {"name":"outside","kind":1,"range":r(0,1),"selectionRange":r(1,3)},
            {"name":"split surrogate","kind":1,"range":r(0,4),"selectionRange":r(1,2)},
            {"name":"bad kind","kind":0,"range":r(0,1),"selectionRange":r(0,1)}
        ]));
        assert_eq!((list.items.len(),list.blocked_external,list.invalid_count),(1,1,3));
        assert_eq!(list.items[0].selection().to_bytes(&Document::from("a😀b")).unwrap(),1..5);
    }

    #[test]
    fn depth_count_and_name_budgets_are_independent() {
        let mut node=leaf();
        for _ in 0..MAX_DEPTH+4 {
            let mut parent=leaf(); parent["children"]=json!([node]);node=parent;
        }
        let list=parse_symbols(json!([node,leaf()]));
        assert!(list.truncated);
        assert_eq!(list.items.len(),usize::from(MAX_DEPTH)+2);
        assert_eq!(list.items.last().unwrap().depth,0);
        let mut nodes=vec![Value::Null;MAX_NODES]; nodes.push(leaf());
        let list=parse_symbols(json!(nodes));
        assert_eq!(list.invalid_count,MAX_NODES);assert!(list.truncated && list.items.is_empty());
        let mut long=leaf();long["name"]=json!("z".repeat(MAX_LABEL));
        let list=parse_symbols(json!(vec![long;MAX_NODES]));
        assert!(list.truncated);assert_eq!(list.items.len(),MAX_NAME_BYTES/MAX_LABEL);
    }
}
