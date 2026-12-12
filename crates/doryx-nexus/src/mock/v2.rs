//! The translation search's GraphQL, answered from the v2 pages (see the parent module).

use serde_json::{Map, Value, json};

use super::{MockPage, State};
use crate::translations::gql::{self, Field};
use crate::translations::names::stem_matches;

/// The answer to one query text.
pub(super) fn answer(st: &State, query: &str) -> Value {
    let fields = match gql::parse(query) {
        Ok(f) => f,
        Err(e) => return json!({"errors": [{"message": format!("Syntax Error: {e}")}]}),
    };
    let cx = gql::estimate(&fields);
    if cx > st.cfg.max_complexity {
        return json!({"data": null, "errors": [{
            "message": format!("Query has complexity of {cx}, which exceeds max complexity of {}", st.cfg.max_complexity),
            "extensions": {"code": "QUERY_TOO_COMPLEX"}
        }]});
    }
    if let Some(f) = fields
        .iter()
        .find(|f| st.cfg.null_aliases.iter().any(|a| a == f.key()))
    {
        return json!({"data": null, "errors": [{"message": "Cannot return null for non-nullable field", "path": [f.key()]}]});
    }
    let mut data = Map::new();
    let mut errors = Vec::new();
    for f in &fields {
        let result = if st.cfg.fail_aliases.iter().any(|a| a == f.key()) {
            Err("Internal server error".to_string())
        } else {
            top(st, f)
        };
        match result {
            Ok(mut v) => {
                if st.cfg.nested_aliases.iter().any(|a| a == f.key()) {
                    let list = if v.is_array() { v.as_array_mut() } else { v["nodes"].as_array_mut() };
                    if let Some(last) = list.and_then(|l| l.last_mut()) {
                        *last = Value::Null;
                    }
                    errors.push(json!({"message": "Internal server error", "path": [f.key(), 0, "name"]}));
                }
                data.insert(f.key().to_string(), v);
            }
            Err(msg) => {
                data.insert(f.key().to_string(), Value::Null);
                errors.push(json!({"message": msg, "path": [f.key()]}));
            }
        }
    }
    if errors.is_empty() {
        json!({"data": data})
    } else {
        json!({"data": data, "errors": errors})
    }
}

fn page(st: &State, id: i64) -> Option<MockPage> {
    st.pages.get(&id).cloned().or_else(|| {
        st.mods.get(&id).map(|m| MockPage {
            mod_id: m.mod_id,
            name: m.name.clone(),
            version: m.version.clone(),
            author: m.author.clone(),
            language: None,
            adult: false,
            created_at: "2024-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            downloads: 10,
        })
    })
}

fn all_pages(st: &State) -> Vec<MockPage> {
    let mut ids: Vec<i64> = st.pages.keys().chain(st.mods.keys()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter().filter_map(|id| page(st, id)).collect()
}

fn top(st: &State, f: &Field) -> Result<Value, String> {
    match f.name.as_str() {
        "mods" => {
            let filter = f
                .args
                .get("filter")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut hits = Vec::new();
            for p in all_pages(st) {
                if matches(&p, &filter)? {
                    hits.push(p);
                }
            }
            let count = f.int_arg("count").unwrap_or(20).clamp(0, 80) as usize;
            let offset = f.int_arg("offset").unwrap_or(0).max(0) as usize;
            let total = hits.len();
            let shown: Vec<MockPage> = hits.into_iter().skip(offset).take(count).collect();
            Ok(list(st, f, total, &shown))
        }
        "mod" => {
            if f.int_arg("gameId") != Some(crate::GAME_ID) {
                return Err("gameId is required".into());
            }
            let p = f
                .int_arg("modId")
                .and_then(|id| page(st, id))
                .ok_or("Mod not found")?;
            Ok(render(st, &p, &f.selection))
        }
        "modFiles" => {
            let id = f.int_arg("modId").ok_or("modId is required")?;
            if page(st, id).is_none() {
                return Err("Mod not found".into());
            }
            let files: Vec<Value> = st
                .files
                .iter()
                .filter(|x| x.mod_id == id)
                .map(|x| {
                    let date = super::file_date(x.file_id);
                    let mut m = Map::new();
                    for s in &f.selection {
                        let v = match s.name.as_str() {
                            "fileId" => json!(x.file_id),
                            "name" => json!(x.name),
                            "version" => json!(x.version),
                            "categoryId" => json!(x.category_id),
                            "date" if st.cfg.iso_file_dates => json!(crate::text::iso_secs(date)),
                            "date" => json!(date),
                            "size" => json!((x.data.len() as u64).div_ceil(1024)),
                            "sizeInBytes" if st.cfg.null_sizes.contains(&x.file_id) => Value::Null,
                            "sizeInBytes" => json!(x.data.len().to_string()),
                            "description" => {
                                json!(format!("[b]{}[/b]<br />Требуется оригинал", x.name))
                            }
                            "uri" => json!(x.file_name),
                            "sqid" => json!(super::sqid(x.file_id)),
                            "manager" => json!(0),
                            _ => Value::Null,
                        };
                        m.insert(s.key().to_string(), v);
                    }
                    Value::Object(m)
                })
                .collect();
            Ok(Value::Array(files))
        }
        other => Err(format!("Cannot query field \"{other}\" on type \"Query\".")),
    }
}

/// `{ totalCount nodes { … } }` of pages.
fn list(st: &State, f: &Field, total: usize, pages: &[MockPage]) -> Value {
    let mut m = Map::new();
    for s in &f.selection {
        let v = match s.name.as_str() {
            "totalCount" => json!(total),
            "nodes" => Value::Array(pages.iter().map(|p| render(st, p, &s.selection)).collect()),
            _ => Value::Null,
        };
        m.insert(s.key().to_string(), v);
    }
    Value::Object(m)
}

fn requirers(st: &State, id: i64) -> Vec<MockPage> {
    let mut out: Vec<i64> = st
        .requirements
        .iter()
        .filter(|(_, nodes)| {
            nodes
                .iter()
                .any(|n| n["modId"].as_str().and_then(|s| s.parse::<i64>().ok()) == Some(id))
        })
        .map(|(k, _)| *k)
        .collect();
    out.sort_unstable();
    out.into_iter().filter_map(|k| page(st, k)).collect()
}

fn requirement_list(st: &State, p: &MockPage, c: &Field) -> Value {
    let nodes = st.requirements.get(&p.mod_id).cloned().unwrap_or_default();
    let count = c.int_arg("count").unwrap_or(20).clamp(0, 80) as usize;
    let offset = c.int_arg("offset").unwrap_or(0).max(0) as usize;
    let mut o = Map::new();
    for x in &c.selection {
        let v = match x.name.as_str() {
            "totalCount" => json!(nodes.len()),
            "nodes" => Value::Array(
                nodes
                    .iter()
                    .skip(offset)
                    .take(count)
                    .map(|n| {
                        let mut nm = Map::new();
                        for y in &x.selection {
                            nm.insert(
                                y.key().to_string(),
                                n.get(&y.name).cloned().unwrap_or(Value::Null),
                            );
                        }
                        Value::Object(nm)
                    })
                    .collect(),
            ),
            _ => Value::Null,
        };
        o.insert(x.key().to_string(), v);
    }
    Value::Object(o)
}

fn render(st: &State, p: &MockPage, sel: &[Field]) -> Value {
    let mut m = Map::new();
    for s in sel {
        let v = match s.name.as_str() {
            "modId" => json!(p.mod_id),
            "uid" | "id" => json!(gql::uid(p.mod_id).to_string()),
            "gameId" => json!(crate::GAME_ID),
            "name" => json!(p.name),
            "version" => json!(p.version),
            "author" => json!(p.author),
            "adultContent" => json!(p.adult),
            "status" => json!(st.cfg.page_status.get(&p.mod_id).map_or("published", String::as_str)),
            "createdAt" => json!(p.created_at),
            "updatedAt" => json!(p.updated_at),
            "downloads" => json!(p.downloads),
            "modRequirements" => {
                let mut r = Map::new();
                for c in &s.selection {
                    let v = match c.name.as_str() {
                        "nexusRequirements" => requirement_list(st, p, c),
                        "modsRequiringThisMod" => {
                            let all = requirers(st, p.mod_id);
                            let count = c.int_arg("count").unwrap_or(20).clamp(0, 80) as usize;
                            let offset = c.int_arg("offset").unwrap_or(0).max(0) as usize;
                            let shown: Vec<MockPage> =
                                all.iter().skip(offset).take(count).cloned().collect();
                            list(st, c, all.len(), &shown)
                        }
                        _ => Value::Null,
                    };
                    r.insert(c.key().to_string(), v);
                }
                Value::Object(r)
            }
            _ => Value::Null,
        };
        m.insert(s.key().to_string(), v);
    }
    Value::Object(m)
}

/// Nexus's filter rules: the conditions of one object combine with its `op` (AND unless `OR`),
/// every value of a list is a condition of its own, a nested `filter` object is one condition.
fn matches(p: &MockPage, f: &Map<String, Value>) -> Result<bool, String> {
    if f.contains_key("modId") && !f.contains_key("gameId") {
        return Err("gameId is required when filtering by modId".into());
    }
    let or = f.get("op").and_then(Value::as_str) == Some("OR");
    let mut conds = Vec::new();
    for (k, v) in f {
        match k.as_str() {
            "op" => {}
            "filter" => {
                for sub in v.as_array().ok_or("filter must be a list")? {
                    conds.push(matches(
                        p,
                        sub.as_object().ok_or("filter items must be objects")?,
                    )?);
                }
            }
            _ => {
                for item in v.as_array().ok_or_else(|| format!("{k} must be a list"))? {
                    conds.push(atomic(
                        p,
                        k,
                        &item["value"],
                        item["op"].as_str().unwrap_or("EQUALS"),
                    )?);
                }
            }
        }
    }
    Ok(if or {
        conds.iter().any(|c| *c)
    } else {
        conds.iter().all(|c| *c)
    })
}

fn atomic(p: &MockPage, key: &str, value: &Value, op: &str) -> Result<bool, String> {
    let s = value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|i| i.to_string()))
        .unwrap_or_default();
    let hit = match key {
        "gameId" => s == crate::GAME_ID.to_string(),
        "languageName" => p.language.as_deref() == Some(s.as_str()),
        "id" => s == gql::uid(p.mod_id).to_string(),
        "modId" => s == p.mod_id.to_string(),
        "nameStemmed" => stem_matches(&s, &p.name),
        "adultContent" => value.as_bool() == Some(p.adult),
        other => return Err(format!("unknown filter {other}")),
    };
    Ok(if op == "NOT_EQUALS" { !hit } else { hit })
}
