//! Shape Warehouse store for Thingiverse. It has no API, so searching opens it in the browser; the files downloaded
//! there come into Shape Warehouse's From Browser tab.

use shapecraft_plugin::{Guest, Values, json, oauth::encode};

struct Store;

impl Guest for Store {
    fn start() -> Result<(), String> {
        Ok(())
    }

    fn panel(_id: String, _values: String) -> Result<String, String> {
        Ok(json!({ "title": "Thingiverse", "controls": [
            { "kind": "note", "text": "Searching Thingiverse in Shape Warehouse opens it in your browser. Turn on From Browser in Shape Warehouse and what you download there shows up ready to insert." }
        ]})
        .to_string())
    }

    fn run(action: String, values: String) -> Result<String, String> {
        let q = Values::parse(&values).str("query");
        match action.as_str() {
            "store.search" if q.trim().is_empty() => Ok(json!({ "open": "https://www.thingiverse.com" }).to_string()),
            "store.search" => {
                Ok(json!({ "open": format!("https://www.thingiverse.com/search?q={}&type=things", encode(q.trim())) }).to_string())
            }
            other => Err(format!("unknown action {other}")),
        }
    }
}

shapecraft_plugin::export!(Store with_types_in shapecraft_plugin::bindings);
