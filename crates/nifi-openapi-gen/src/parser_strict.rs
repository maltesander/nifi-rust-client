//! Strict-parsing panic helpers. A panic from here means the OpenAPI spec
//! contains a shape nifi-openapi-gen has never seen before. Investigate it,
//! then teach the parser about it (see `content_type.rs` for request/response
//! bodies, `parser.rs` scalar-type match arms for field and query types).

pub fn unknown_shape_message(kind: &str, json_pointer: &str, detail: &str) -> String {
    format!(
        "nifi-openapi-gen: unknown {kind} at {json_pointer} ({detail}). \
         This means the OpenAPI spec has a shape the generator doesn't handle. \
         Investigate in crates/nifi-openapi-gen/src/parser.rs and, if the shape \
         is legitimate, add a new match arm. Do not extend a \
         catch-all arm for it, because new shapes must stay visible."
    )
}

#[track_caller]
pub fn panic_unknown(kind: &str, json_pointer: &str, detail: &str) -> ! {
    panic!("{}", unknown_shape_message(kind, json_pointer, detail));
}

/// Panic if a name in the spec could be more than a name once it is written into
/// Rust source.
///
/// Object keys, operation ids, parameter names, tags, references and enum values
/// become identifiers, string literals or paths in generated code. Descriptions
/// may hold any text, because they only go into comments.
#[track_caller]
pub fn check_names(value: &serde_json::Value, pointer: &str) {
    use serde_json::Value;

    let check = |name: &str, at: &str| {
        let allowed = |c: char| c.is_ascii_alphanumeric() || " _-./{}$#*+:".contains(c);
        if !name.chars().all(allowed) {
            panic_unknown("name", at, &format!("unexpected character in {name:?}"));
        }
    };
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                // NiFi uses sentences as names of security schemes. They only go
                // into comments.
                if key == "security" || key == "securitySchemes" {
                    continue;
                }
                let at = format!("{pointer}/{key}");
                check(key, &at);
                match (key.as_str(), child) {
                    ("operationId" | "name" | "$ref", Value::String(name)) => check(name, &at),
                    ("tags" | "enum", Value::Array(names)) => {
                        for name in names.iter().filter_map(Value::as_str) {
                            check(name, &at);
                        }
                    }
                    _ => {}
                }
                check_names(child, &at);
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                check_names(item, &format!("{pointer}/{i}"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::check_names;
    use serde_json::json;

    #[test]
    fn descriptions_may_hold_any_text() {
        check_names(
            &json!({ "paths": { "/a/{id}": { "get": { "operationId": "getA", "description": "a \"b\"\n(c)" } } } }),
            "#",
        );
    }

    #[test]
    #[should_panic(expected = "unknown name at #/get/operationId")]
    fn code_in_an_operation_id_is_refused() {
        check_names(&json!({ "get": { "operationId": "a() {}\nfn b" } }), "#");
    }

    #[test]
    #[should_panic(expected = "unknown name")]
    fn a_quote_in_a_property_name_is_refused() {
        check_names(&json!({ "properties": { "a\")] x": {} } }), "#");
    }
}
