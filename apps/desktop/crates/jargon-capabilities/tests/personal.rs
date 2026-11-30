#![allow(
    clippy::unwrap_used,
    reason = "fixture helpers fail the test when the temporary tree cannot be written"
)]
use jargon_capabilities::*;
use std::{cell::Cell, fs, path::Path};
fn scope() -> CapabilityScope {
    CapabilityScope {
        destination_id: uuid::Uuid::new_v4().to_string(),
        project_id: uuid::Uuid::new_v4().to_string(),
        adapter: DestinationAdapter::CodexProjectSkills,
        app_version: "fixture".into(),
        account_scope: "fixture".into(),
    }
}
fn skill(home: &Path, name: &str, bytes: &str) {
    let dir = home.join(".agents/skills").join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), bytes).unwrap();
}
#[test]
fn metadata_only_skips_bad_entries_and_never_admits_links_or_nested_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    skill(&home, "good", "---\nname: good\ndescription: Useful metadata.\nlicense: MIT\nmetadata:\n  tags: [private]\n---\nSECRET_BODY\n");
    skill(&home, "bad", "---\nname: bad\ndescription: *alias\n---\n");
    skill(
        &home,
        "huge",
        &format!(
            "---\nname: huge\ndescription: {}\n---\n",
            "x".repeat(MAX_METADATA_BYTES)
        ),
    );
    skill(
        &home,
        "wrong",
        "---\nname: other\ndescription: Mismatched.\n---\n",
    );
    skill(
        &home,
        "unsafe name",
        "---\nname: other\ndescription: Mismatched.\n---\n",
    );
    skill(
        &home,
        "container/nested",
        "---\nname: nested\ndescription: Not direct.\n---\n",
    );
    fs::create_dir_all(home.join(".agents/skills/good/assets")).unwrap();
    fs::write(
        home.join(".agents/skills/good/assets/private.txt"),
        "SECRET_ASSET",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        home.join(".agents/skills/good"),
        home.join(".agents/skills/linked"),
    )
    .unwrap();
    fs::create_dir_all(home.join(".agents/skills/hard")).unwrap();
    fs::hard_link(
        home.join(".agents/skills/bad/SKILL.md"),
        home.join(".agents/skills/hard/SKILL.md"),
    )
    .unwrap();
    let scan = discover_personal(&home, &scope(), &|| true).unwrap();
    assert_eq!(scan.rows.len(), 1);
    assert_eq!(scan.skipped, 7);
    let json = serde_json::to_string(&scan.rows).unwrap();
    for omitted in [
        "SECRET_BODY",
        "SECRET_ASSET",
        "private",
        "nested",
        "license",
        "tags",
    ] {
        assert!(!json.contains(omitted), "{omitted}");
    }
    assert_eq!(
        scan.rows[0].provenance.method,
        SourceMethod::PersonalSkillMetadata
    );
    assert!(read_skill_for_review(&home, &scan.rows[0]).is_err());
}
#[test]
fn stamp_tracks_changed_deleted_and_repaired_metadata_without_body_content() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let scope = scope();
    skill(
        &home,
        "good",
        "---\nname: good\ndescription: First.\n---\nbody\n",
    );
    let first = discover_personal(&home, &scope, &|| true).unwrap();
    skill(
        &home,
        "good",
        "---\nname: good\ndescription: Other.\n---\nbody\n",
    );
    let changed = discover_personal(&home, &scope, &|| true).unwrap();
    assert_ne!(first.stamp, changed.stamp);
    fs::remove_file(home.join(".agents/skills/good/SKILL.md")).unwrap();
    let deleted = discover_personal(&home, &scope, &|| true).unwrap();
    assert!(deleted.rows.is_empty());
    assert_ne!(changed.stamp, deleted.stamp);
    skill(
        &home,
        "good",
        "---\nname: good\ndescription: Repaired.\n---\nbody\n",
    );
    assert_ne!(
        deleted.stamp,
        discover_personal(&home, &scope, &|| true).unwrap().stamp
    );
}
#[test]
fn cancellation_and_entry_budgets_fail_closed_and_root_links_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    skill(&home, "good", "---\nname: good\ndescription: Valid.\n---\n");
    let count = Cell::new(0);
    assert!(discover_personal(&home, &scope(), &|| {
        count.set(count.get() + 1);
        count.get() < 10
    })
    .is_err());
    let link = home.join("linked-home");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    assert!(discover_personal(&link, &scope(), &|| true).is_err());
    for i in 0..MAX_PERSONAL_ENTRIES {
        fs::create_dir(home.join(format!(".agents/skills/extra-{i}"))).unwrap();
    }
    assert!(matches!(
        discover_personal(&home, &scope(), &|| true),
        Err(RegistryError::TooLarge)
    ));
}
#[test]
fn personal_compatibility_does_not_relax_project_frontmatter() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let scope = scope();
    skill(
        &home,
        "good",
        "---\nname: good\ndescription: Valid.\nlicense: MIT\n---\n",
    );
    assert_eq!(
        discover_personal(&home, &scope, &|| true)
            .unwrap()
            .rows
            .len(),
        1
    );
    let destination = DestinationRecord {
        scope,
        label: "test".into(),
        project_label: "test".into(),
        project_root: home.to_str().unwrap().into(),
        excluded_sources: vec![],
        revision: 1,
        discovery_enabled: true,
        personal_discovery_enabled: false,
    };
    assert!(matches!(
        discover_project(&destination, &|| true),
        Err(RegistryError::UnsupportedMetadata)
    ));
}
