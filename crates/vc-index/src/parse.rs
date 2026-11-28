use std::path::Path;
use tree_sitter::{Language, Node, Parser};
use vc_protocol::IndexSymbol;

pub(crate) fn language(path: &str) -> (&'static str, Option<Language>) {
    match Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
    {
        "rs" => ("rust", Some(tree_sitter_rust::LANGUAGE.into())),
        "ts" | "mts" | "cts" => (
            "typescript",
            Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        ),
        "tsx" => ("tsx", Some(tree_sitter_typescript::LANGUAGE_TSX.into())),
        "js" | "jsx" | "mjs" | "cjs" => {
            ("javascript", Some(tree_sitter_javascript::LANGUAGE.into()))
        }
        "py" | "pyi" => ("python", Some(tree_sitter_python::LANGUAGE.into())),
        "go" => ("go", Some(tree_sitter_go::LANGUAGE.into())),
        "md" => ("markdown", None),
        "toml" => ("toml", None),
        "json" => ("json", None),
        "css" => ("css", None),
        "html" => ("html", None),
        _ => ("other", None),
    }
}

#[derive(Debug)]
pub(crate) struct Import {
    pub raw: String,
    pub line: u32,
    pub module: String,
    pub target: String,
}

pub(crate) fn parse(path: &str, source: &str) -> (Vec<IndexSymbol>, Vec<Import>) {
    let (lang, grammar) = language(path);
    let mut parser = Parser::new();
    let Some(grammar) = grammar else {
        return Default::default();
    };
    if parser.set_language(&grammar).is_err() {
        return Default::default();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Default::default();
    };
    let mut output = Extraction {
        path,
        source,
        lang,
        symbols: Vec::new(),
        imports: Vec::new(),
    };
    let mut pending = vec![(tree.root_node(), None, false)];
    while let Some((node, container, nested)) = pending.pop() {
        let (container, nested) = output.collect(node, container, nested);
        let mut cursor = node.walk();
        let children: Vec<_> = node.named_children(&mut cursor).collect();
        pending.extend(
            children
                .into_iter()
                .rev()
                .map(|child| (child, container, nested)),
        );
    }
    (output.symbols, output.imports)
}

struct Extraction<'a> {
    path: &'a str,
    source: &'a str,
    lang: &'a str,
    symbols: Vec<IndexSymbol>,
    imports: Vec<Import>,
}

impl<'a> Extraction<'a> {
    fn text(&self, node: Node<'_>) -> &'a str {
        node.utf8_text(self.source.as_bytes()).unwrap_or_default()
    }

    fn column(&self, byte: usize, column: usize) -> u32 {
        self.source
            .get(byte.saturating_sub(column)..byte)
            .map_or(1, |text| text.encode_utf16().count() as u32 + 1)
    }

    fn collect(
        &mut self,
        node: Node<'_>,
        container: Option<&'a str>,
        nested: bool,
    ) -> (Option<&'a str>, bool) {
        let mut current = container;
        let children_nested = nested
            || matches!(
                node.kind(),
                "function_item"
                    | "function_declaration"
                    | "function_definition"
                    | "method_definition"
                    | "method_declaration"
                    | "arrow_function"
                    | "function_expression"
            );
        let name = node.child_by_field_name("name");
        let kind = match node.kind() {
            "function_item"
            | "function_signature_item"
            | "function_declaration"
            | "function_definition"
            | "function_signature"
            | "generator_function_declaration" => {
                Some(if container.is_some() && self.is_method(node) {
                    "method"
                } else {
                    "function"
                })
            }
            "method_definition" | "method_declaration" | "method_signature" => Some("method"),
            "class_definition" | "class_declaration" | "abstract_class_declaration" => {
                Some("class")
            }
            "struct_item" => Some("struct"),
            "enum_item" | "enum_declaration" => Some("enum"),
            "interface_declaration" => Some("interface"),
            "trait_item" => Some("trait"),
            "type_item" | "type_alias_declaration" | "type_alias" => Some("type"),
            "type_spec" => Some(
                match node.child_by_field_name("type").map(|item| item.kind()) {
                    Some("struct_type") => "struct",
                    Some("interface_type") => "interface",
                    _ => "type",
                },
            ),
            "mod_item" | "internal_module" | "module" if name.is_some() => Some("module"),
            "const_item" | "static_item" | "const_spec" if !nested => Some("constant"),
            "var_spec" if !nested => Some("variable"),
            "variable_declarator" if !nested => Some(
                if node.child_by_field_name("value").is_some_and(|value| {
                    matches!(
                        value.kind(),
                        "arrow_function" | "function_expression" | "generator_function"
                    )
                }) {
                    "function"
                } else if node
                    .parent()
                    .and_then(|parent| parent.child_by_field_name("kind"))
                    .is_some_and(|kind| self.text(kind) == "const")
                {
                    "constant"
                } else {
                    "variable"
                },
            ),
            "assignment" if self.lang == "python" && !nested && container.is_none() => {
                Some("variable")
            }
            _ => None,
        };
        if node.kind() == "impl_item" {
            current = node.child_by_field_name("type").map(|part| self.text(part));
        }
        let name = name.or_else(|| {
            (node.kind() == "assignment")
                .then(|| node.child_by_field_name("left"))
                .flatten()
                .filter(|part| part.kind() == "identifier")
        });
        if let (Some(kind), Some(name)) = (kind, name) {
            let title = self.text(name);
            let start = name.start_position();
            let end = name.end_position();
            let signature = if node.kind() == "variable_declarator" {
                node.parent().unwrap_or(node)
            } else {
                node
            };
            let receiver = (self.lang == "go" && kind == "method")
                .then(|| {
                    let receiver = node.child_by_field_name("receiver")?;
                    let bind = receiver.named_child(0)?;
                    let typ = bind.child_by_field_name("type")?;
                    Some(self.text(typ).trim_start_matches('*'))
                })
                .flatten();
            self.symbols.push(IndexSymbol {
                name: title.into(),
                kind: kind.into(),
                path: self.path.into(),
                container: receiver.or(container).map(str::to_owned),
                start_line: start.row as u32 + 1,
                start_col: self.column(name.start_byte(), start.column),
                end_line: end.row as u32 + 1,
                end_col: self.column(name.end_byte(), end.column),
                signature: self
                    .text(signature)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(200)
                    .collect(),
            });
            if matches!(
                kind,
                "class" | "struct" | "enum" | "interface" | "trait" | "module"
            ) {
                current = Some(title);
            }
        }
        self.import(node);
        (current, children_nested)
    }

    fn is_method(&self, node: Node<'_>) -> bool {
        let mut parent = node.parent();
        while let Some(value) = parent {
            match value.kind() {
                "impl_item" | "trait_item" | "class_definition" => return true,
                "function_item" | "function_definition" | "mod_item" => return false,
                _ => parent = value.parent(),
            }
        }
        false
    }

    fn import(&mut self, node: Node<'_>) {
        let source = self.source;
        let text = |node: Node<'_>| node.utf8_text(source.as_bytes()).unwrap_or_default();
        let line = node.start_position().row as u32 + 1;
        let mut add = |raw: &str, module: &str, target: &str| {
            if !raw.is_empty() {
                self.imports.push(Import {
                    raw: raw.into(),
                    line,
                    module: module.into(),
                    target: target.into(),
                });
            }
        };
        match node.kind() {
            "import_statement" | "export_statement"
                if matches!(self.lang, "typescript" | "tsx" | "javascript") =>
            {
                if let Some(part) = node.child_by_field_name("source") {
                    let raw = text(part).trim_matches(['\'', '"']);
                    add(raw, raw, "");
                }
            }
            "call_expression" if matches!(self.lang, "typescript" | "tsx" | "javascript") => {
                if node
                    .child_by_field_name("function")
                    .is_some_and(|part| text(part) == "require")
                    && let Some(part) = node
                        .child_by_field_name("arguments")
                        .and_then(|args| {
                            (args.named_child_count() == 1)
                                .then(|| args.named_child(0))
                                .flatten()
                        })
                        .filter(|item| item.kind() == "string")
                {
                    let raw = text(part).trim_matches(['\'', '"']);
                    add(raw, raw, "");
                }
            }
            "import_spec" if self.lang == "go" => {
                if let Some(part) = node.child_by_field_name("path") {
                    let raw = text(part).trim_matches(['"', '`']);
                    add(raw, raw, "");
                }
            }
            "import_from_statement" if self.lang == "python" => {
                if let Some(part) = node.child_by_field_name("module_name") {
                    let module = text(part);
                    let mut cursor = node.walk();
                    let mut names = node.children_by_field_name("name", &mut cursor).peekable();
                    if names.peek().is_none() {
                        add(module, module, "");
                    }
                    for name in names {
                        let target = name
                            .child_by_field_name("name")
                            .map_or_else(|| text(name), |part| text(part));
                        add(&format!("{module} import {target}"), module, target);
                    }
                }
            }
            "import_statement" if self.lang == "python" => {
                let mut cursor = node.walk();
                for name in node.children_by_field_name("name", &mut cursor) {
                    let raw = name
                        .child_by_field_name("name")
                        .map_or_else(|| text(name), |part| text(part));
                    add(raw, raw, "");
                }
            }
            "mod_item" if node.child_by_field_name("body").is_none() => {
                if let Some(part) = node.child_by_field_name("name") {
                    let raw = text(part);
                    add(&format!("mod {raw}"), raw, "mod");
                }
            }
            "use_declaration" => {
                if let Some(part) = node.child_by_field_name("argument") {
                    let raw = text(part);
                    add(raw, raw, "use");
                }
            }
            _ => {}
        }
    }
}
