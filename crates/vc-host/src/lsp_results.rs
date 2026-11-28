use serde_json::Value;

const COMPLETION: &[&str] = &[
    "label",
    "kind",
    "documentation",
    "detail",
    "insertText",
    "insertTextFormat",
    "sortText",
    "filterText",
    "commitCharacters",
    "additionalTextEdits",
    "textEdit",
    "data",
];
const LOCATION: &[&str] = &[
    "uri",
    "range",
    "targetUri",
    "targetRange",
    "targetSelectionRange",
];
const EDIT: &[&str] = &["range", "newText"];

fn fields(value: &mut Value, keys: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|key, _| keys.contains(&key.as_str()));
    }
}

fn list(value: &mut Value, mut item: impl FnMut(&mut Value)) {
    if let Some(list) = value.as_array_mut() {
        list.iter_mut().for_each(item);
    } else if value.is_object() {
        item(value);
    }
}

fn completion(value: &mut Value) {
    fields(value, COMPLETION);
    if let Some(edits) = value.get_mut("additionalTextEdits") {
        list(edits, |item| fields(item, EDIT));
    }
}

fn symbol(value: &mut Value) {
    fields(
        value,
        &[
            "name",
            "kind",
            "range",
            "selectionRange",
            "children",
            "location",
        ],
    );
    if let Some(children) = value.get_mut("children") {
        list(children, symbol);
    }
    if let Some(location) = value.get_mut("location") {
        fields(location, LOCATION);
    }
}

pub(super) fn project(method: &str, mut value: Value) -> Value {
    match method {
        "textDocument/completion" => {
            if value.is_array() {
                list(&mut value, completion);
            } else {
                fields(&mut value, &["isIncomplete", "items"]);
                if let Some(items) = value.get_mut("items") {
                    list(items, completion);
                }
            }
        }
        "completionItem/resolve" => completion(&mut value),
        "textDocument/hover" => fields(&mut value, &["contents", "range"]),
        "textDocument/signatureHelp" => fields(
            &mut value,
            &["signatures", "activeParameter", "activeSignature"],
        ),
        "textDocument/definition" | "textDocument/references" => {
            list(&mut value, |item| fields(item, LOCATION))
        }
        "textDocument/documentSymbol" => list(&mut value, symbol),
        "textDocument/formatting" => list(&mut value, |item| fields(item, EDIT)),
        "textDocument/prepareRename" => fields(
            &mut value,
            &["start", "end", "range", "placeholder", "defaultBehavior"],
        ),
        "textDocument/rename" => {
            fields(&mut value, &["changes", "documentChanges"]);
            if let Some(changes) = value.get_mut("changes").and_then(Value::as_object_mut) {
                for edits in changes.values_mut() {
                    list(edits, |item| fields(item, EDIT));
                }
            }
            if let Some(changes) = value.get_mut("documentChanges") {
                list(changes, |change| {
                    fields(change, &["kind", "textDocument", "edits"]);
                    if let Some(edits) = change.get_mut("edits") {
                        list(edits, |item| fields(item, EDIT));
                    }
                });
            }
        }
        _ => {}
    }
    value
}
