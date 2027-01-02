use super::model::*;
use serde_json::json;

fn doc(catalog: &Catalog) -> Document {
    let mut data = catalog.blank("custom", "2024-02-29");
    data.title = "记录 A".into();
    data.fields
        .insert("files".into(), "report.csv\nsummary.txt".into());
    data
}
fn owner(instance: &str) -> Workspace {
    Some(("demo".into(), instance.into()))
}

#[test]
fn catalogue_entries_roundtrip_without_mutating_the_template() {
    let c = Catalog::load().unwrap();
    for template in &c.templates {
        let mut data = doc(&c);
        data.template = template.id.clone();
        for i in 1..=3 {
            data.fields
                .insert(format!("detail{i}"), format!("column {i}"));
        }
        let bytes = serde_json::to_vec(&data).unwrap();
        assert_eq!(c.import(&bytes), Some(data));
        assert!(
            c.search(&template.id.to_uppercase(), &template.group)
                .iter()
                .any(|t| t.id == template.id)
        );
    }
    assert!(c.search("", "不存在的分类").is_empty());
}

#[test]
fn utf16_limits_real_dates_and_multiline_fields_match_the_archive_contract() {
    let c = Catalog::load().unwrap();
    for (id, value) in [
        ("date", "1900-02-29"),
        ("date", "0000-01-01"),
        ("date", "2024-13-01"),
        ("date", "2024-01-32"),
        ("date", "2024-1-01"),
        ("unknown", "data"),
        ("instrument", "a\nb"),
        ("results", "a\0b"),
        ("sample", &"😀".repeat(129)),
        ("detail3", &"a".repeat(513)),
    ] {
        let mut data = doc(&c);
        data.fields.insert(id.into(), value.into());
        assert!(!c.valid(&data), "{id}");
    }
    let mut data = doc(&c);
    data.fields.insert("sample".into(), "😀".repeat(128));
    data.fields.insert("date".into(), "2000-02-29".into());
    data.fields
        .insert("review".into(), "text\r\nnext\tline".into());
    assert!(c.valid(&data));
    data.title = "   ".into();
    assert!(!c.valid(&data));
}

#[test]
fn reject_invalid_json_encoding_structure_and_size() {
    let c = Catalog::load().unwrap();
    let data = doc(&c);
    let bom = format!("\u{feff}{}", serde_json::to_string(&data).unwrap());
    assert_eq!(c.import(bom.as_bytes()), Some(data.clone()));
    assert!(c.import(&[0xff, 0x80]).is_none());
    assert!(c.import(&[b' '; MAX_BYTES + 1]).is_none());
    for (key, value) in [
        ("extra", json!(true)),
        ("fields", json!(["x"])),
        ("format", json!("other")),
        ("template", json!("unknown")),
        ("title", json!(false)),
    ] {
        let mut value_map = json!(data);
        value_map[key] = value;
        assert!(
            c.import(&serde_json::to_vec(&value_map).unwrap()).is_none(),
            "{key}"
        );
    }
}

#[test]
fn update_and_removal_are_bound_to_original_identity_and_revision() {
    let c = Catalog::load().unwrap();
    let data = doc(&c);
    let draft = Draft::new(data.clone(), true);
    assert_eq!(draft.mutation(Some(&data)), Some(("POST", json!(data))));
    assert_eq!(draft.mutation(None), None);
    let reply = json!({"id":"abc","revision":3,"data":data});
    assert!(c.read(reply.clone(), Some("other")).is_none());
    let draft = c.read(reply, Some("abc")).unwrap();
    assert_eq!(
        draft.mutation(Some(&data)),
        Some(("PUT", json!({"revision":3,"data":data})))
    );
    assert_eq!(
        draft.mutation(None),
        Some(("DELETE", json!({"confirm":"abc","revision":3})))
    );
}

#[test]
fn unassigned_file_does_not_overwrite_an_existing_workspace_draft() {
    let c = Catalog::load().unwrap();
    let blank = || c.blank("custom", "2024-02-29");
    let mut state = State::default();
    state.bind(None, blank());
    *state.current_mut() = Draft::new(doc(&c), true);
    state.bind(owner("a"), blank());
    assert!(!state.drafts.contains_key(&None));
    assert_eq!(state.current().data.title, "记录 A");
    state.bind(None, blank());
    let mut b = doc(&c);
    b.title = "记录 B".into();
    *state.current_mut() = Draft::new(b, true);
    state.bind(owner("a"), blank());
    assert_eq!(state.current().data.title, "记录 A");
    assert_eq!(state.drafts[&None].data.title, "记录 B");
    state.bind(owner("new-instance"), blank());
    assert!(!state.current().dirty);
    assert!(state.current().data.title.is_empty());
}

#[test]
fn late_save_completes_only_for_its_original_workspace_and_never_revives_retired_drafts() {
    let c = Catalog::load().unwrap();
    let mut state = State::default();
    state.bind(owner("a"), doc(&c));
    state.current_mut().writing = Some(8);
    state.bind(owner("b"), doc(&c));
    assert!(!state.finish(&owner("a"), 7, None));
    assert_eq!(state.drafts[&owner("a")].writing, Some(8));
    let saved = c.read(json!({"id":"abc","revision":1,"data":doc(&c)}), None);
    assert!(!state.finish(&owner("a"), 8, saved));
    assert!(state.current().prior.is_none());
    assert_eq!(
        state.drafts[&owner("a")].prior.as_ref().unwrap().revision,
        1
    );
    state.drafts.remove(&owner("a"));
    assert!(!state.finish(&owner("a"), 8, Some(Draft::new(doc(&c), false))));
    assert!(!state.drafts.contains_key(&owner("a")));
    state.current_mut().writing = Some(11);
    state.current_mut().dirty = true;
    assert!(state.finish(&owner("b"), 11, None));
    assert!(state.current().dirty);
    assert_eq!(state.current().writing, None);
}
