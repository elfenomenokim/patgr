use std::collections::{BTreeSet, HashMap};

use tree_sitter::{Language as Grammar, Node, Parser};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Language {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    C,
    Cpp,
}

impl Language {
    pub(super) fn for_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "rs" => Self::Rust,
            "py" | "pyi" => Self::Python,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "ipp" => Self::Cpp,
            _ => return None,
        })
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript",
            Self::TypeScript | Self::Tsx => "TypeScript",
            Self::C => "C",
            Self::Cpp => "C++",
        }
    }

    fn grammar(self) -> Grammar {
        match self {
            Self::Rust => tree_sitter_rust::LANGUAGE.into(),
            Self::Python => tree_sitter_python::LANGUAGE.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::C => tree_sitter_c::LANGUAGE.into(),
            Self::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        }
    }
}

pub(super) struct Feature {
    pub kind: &'static str,
    pub symbol: String,
    pub public: bool,
    pub context: Vec<String>,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
}

#[derive(Default)]
pub(super) struct Extractor(HashMap<Language, Parser>);

impl Extractor {
    pub(super) fn parse(&mut self, language: Language, text: &str, limit: usize) -> Vec<Feature> {
        let parser = self.0.entry(language).or_insert_with(|| {
            let mut parser = Parser::new();
            // These grammars are bundled at build time, not loaded from the repository.
            parser
                .set_language(&language.grammar())
                .expect("bundled tree-sitter grammar");
            parser
        });
        let Some(tree) = parser.parse(text, None) else {
            return vec![];
        };
        let mut found = Vec::new();
        walk(tree.root_node(), |node| {
            if let Some(feature) = feature(node, language, text) {
                found.push(feature);
            }
            found.len() < limit
        });
        found
    }
}

// Explicit cursor traversal: deep untrusted syntax never becomes a deep Rust call stack.
fn walk(root: Node<'_>, mut visit: impl FnMut(Node<'_>) -> bool) {
    let mut cursor = root.walk();
    loop {
        if !visit(cursor.node()) {
            return;
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == root {
                return;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

fn feature(node: Node<'_>, language: Language, text: &str) -> Option<Feature> {
    // Ignore inline Rust test modules too, not only separate test files.
    if language == Language::Rust
        && std::iter::successors(Some(node), Node::parent).any(|p| {
            p.kind() == "mod_item"
                && p.child_by_field_name("name")
                    .and_then(|n| identifier(n, text))
                    .as_deref()
                    == Some("tests")
        })
    {
        return None;
    }
    if let Some(evidence) = context(node, language, text) {
        return Some(evidence);
    }
    let field = |key| node.child_by_field_name(key);
    let (kind, name, definition) = match node.kind() {
        "function_item"
        | "function_definition"
        | "function_declaration"
        | "generator_function_declaration"
        | "method_definition" => (
            "function",
            field("name").or_else(|| field("declarator").and_then(declarator_name))?,
            node,
        ),
        "variable_declarator" => {
            let value = field("value")?;
            if !matches!(
                value.kind(),
                "arrow_function" | "function_expression" | "generator_function"
            ) {
                return None;
            }
            ("function", field("name")?, value)
        }
        "struct_item" | "struct_specifier" | "union_item" | "union_specifier" | "enum_item"
        | "enum_specifier" | "class_definition" | "class_declaration" | "class_specifier" => {
            field("body")?;
            ("type", field("name")?, node)
        }
        "trait_item" | "interface_declaration" => ("interface", field("name")?, node),
        "mod_item" | "namespace_definition" => ("module", field("name")?, node),
        _ => return None,
    };
    let symbol = identifier(name, text)?;
    let facts = if kind == "function" {
        let body = definition.child_by_field_name("body")?;
        if body.named_child_count() == 0
            && matches!(
                body.kind(),
                "block" | "statement_block" | "compound_statement"
            )
        {
            return None;
        }
        flow(body, language, text)
    } else {
        Vec::new()
    };
    let public = match language {
        Language::Rust => {
            let mut cursor = node.walk();
            let mut children = node.named_children(&mut cursor);
            children.any(|n| n.kind() == "visibility_modifier")
        }
        Language::Python => !symbol.starts_with('_'),
        Language::C | Language::Cpp => {
            let mut cursor = node.walk();
            let mut children = node.named_children(&mut cursor);
            !children.any(|n| {
                n.kind() == "storage_class_specifier"
                    && n.utf8_text(text.as_bytes()).ok() == Some("static")
            })
        }
        Language::JavaScript | Language::TypeScript | Language::Tsx => {
            std::iter::successors(node.parent(), Node::parent)
                .take(4)
                .any(|p| p.kind() == "export_statement")
        }
    };
    let mut feature = signal(node, kind, symbol, public, facts);
    if let Some(body) = definition.child_by_field_name("body") {
        if let Some(signature) = text.get(node.start_byte()..body.start_byte()) {
            feature.signature = signature.chars().take(220).collect();
        }
    }
    Some(feature)
}

fn signal(
    node: Node<'_>,
    kind: &'static str,
    symbol: String,
    public: bool,
    context: Vec<String>,
) -> Feature {
    let start_line = node.start_position().row + 1;
    let end = node.end_position();
    let end_line = (end.row + usize::from(end.column != 0)).max(start_line);
    Feature {
        kind,
        symbol,
        public,
        context,
        signature: String::new(),
        start_line,
        end_line,
    }
}

fn context(node: Node<'_>, language: Language, text: &str) -> Option<Feature> {
    let field = |key| node.child_by_field_name(key);
    match node.kind() {
        "line_comment" | "block_comment" | "comment" => {
            let snippet = node.utf8_text(text.as_bytes()).ok()?;
            ["//!", "///", "/*!", "/**"]
                .iter()
                .any(|start| snippet.starts_with(start))
                .then(|| {
                    signal(
                        node,
                        "documentation",
                        String::new(),
                        false,
                        vec![snippet.chars().take(600).collect()],
                    )
                })
        }
        "expression_statement"
            if language == Language::Python
                && node.parent().is_some_and(|p| p.kind() == "module")
                && node.prev_named_sibling().is_none() =>
        {
            let doc = node
                .named_child(0)
                .filter(|n| n.kind() == "string")?
                .utf8_text(text.as_bytes())
                .ok()?;
            Some(signal(
                node,
                "documentation",
                String::new(),
                false,
                vec![doc.chars().take(600).collect()],
            ))
        }
        "const_item" | "variable_declarator" | "assignment" | "init_declarator" => {
            let name = ["name", "left", "declarator"].into_iter().find_map(field)?;
            let name = identifier(name, text)?;
            if node.kind() != "const_item"
                && (!name.contains(char::is_uppercase) || name.contains(char::is_lowercase))
            {
                return None;
            }
            let value = field("value").or_else(|| field("right"))?;
            if !matches!(
                value.kind(),
                "string" | "string_literal" | "raw_string_literal" | "concatenated_string"
            ) {
                return None;
            }
            let value = value.utf8_text(text.as_bytes()).ok()?;
            Some(signal(
                node,
                "constant",
                name,
                false,
                vec![value.chars().take(320).collect()],
            ))
        }
        _ => None,
    }
}

fn declarator_name(mut node: Node<'_>) -> Option<Node<'_>> {
    while let Some(next) = node
        .child_by_field_name("declarator")
        .or_else(|| node.child_by_field_name("name"))
    {
        node = next;
    }
    Some(node)
}

fn identifier(node: Node<'_>, text: &str) -> Option<String> {
    let s = node
        .utf8_text(text.as_bytes())
        .ok()?
        .trim_start_matches("r#");
    let mut chars = s.chars();
    let first = chars.next()?;
    (s.len() <= 80
        && (first.is_alphabetic() || matches!(first, '_' | '$'))
        && chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$'))
        && !super::repo::secret_like(s))
    .then(|| s.to_owned())
}

fn callee(mut node: Node<'_>, text: &str) -> Option<String> {
    // For obj.method and ns::function, report the spelling, not a resolved target.
    while let Some(next) = ["field", "attribute", "property", "name", "function"]
        .iter()
        .find_map(|key| node.child_by_field_name(key))
    {
        node = next;
    }
    identifier(node, text)
}

fn call_name(node: Node<'_>, text: &str) -> Option<String> {
    match node.kind() {
        "call" | "call_expression" | "new_expression" => node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("constructor"))
            .and_then(|child| callee(child, text)),
        "macro_invocation" => node
            .child_by_field_name("macro")
            .and_then(|child| callee(child, text)),
        _ => None,
    }
}

fn flow(body: Node<'_>, language: Language, text: &str) -> Vec<String> {
    let mut calls = BTreeSet::new();
    let mut assignments = BTreeSet::new();
    let mut branches = false;
    let mut loops = false;
    let mut returns = false;
    let mut visited = 0;
    walk(body, |node| {
        visited += 1;
        if calls.len() < 5 {
            if let Some(name) = call_name(node, text) {
                calls.insert(name);
            }
        }
        match node.kind() {
            "if_statement"
            | "if_expression"
            | "elif_clause"
            | "switch_statement"
            | "match_expression"
            | "match_statement"
            | "conditional_expression"
            | "ternary_expression" => branches = true,
            "while_statement" | "while_expression" | "for_statement" | "for_expression"
            | "for_in_statement" | "loop_expression" | "do_statement" => loops = true,
            "return_statement" | "return_expression" => returns = true,
            "let_declaration"
            | "variable_declarator"
            | "assignment"
            | "assignment_expression"
            | "init_declarator"
                if assignments.len() < 3 =>
            {
                let target = ["pattern", "name", "left", "declarator"]
                    .iter()
                    .find_map(|key| node.child_by_field_name(key))
                    .and_then(declarator_name)
                    .and_then(|target| identifier(target, text));
                let source = ["value", "right"]
                    .iter()
                    .find_map(|key| node.child_by_field_name(key))
                    .and_then(|value| call_name(value, text));
                if let (Some(dst), Some(src)) = (target, source) {
                    assignments.insert(format!("{src} to {dst}"));
                }
            }
            _ => {}
        }
        visited < 4000
    });
    let mut facts = Vec::new();
    if !calls.is_empty() {
        facts.push(format!(
            "contains calls named {}",
            calls.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if !assignments.is_empty() {
        facts.push(format!(
            "assigns call results from {}",
            assignments.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if branches {
        facts.push("branches on conditions".to_owned());
    }
    if loops {
        facts.push("contains a loop".to_owned());
    }
    let mut cursor = body.walk();
    let tail = body.named_children(&mut cursor).last();
    if returns {
        facts.push("contains an explicit return".to_owned());
    } else if language == Language::Rust
        && tail.is_some_and(|n| {
            !n.kind().ends_with("statement") && !n.kind().ends_with("declaration") && !n.is_extra()
        })
    {
        facts.push("ends in a tail expression".to_owned());
    } else if !matches!(
        body.kind(),
        "block" | "statement_block" | "compound_statement"
    ) {
        facts.push("has an expression body".to_owned());
    }
    facts
}
