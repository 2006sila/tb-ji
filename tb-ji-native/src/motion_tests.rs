use super::*;
use std::{
    env,
    time::{SystemTime, UNIX_EPOCH},
};

const MANIFEST: &str = r#"{
    "idle": "idle",
    "fallback": { "path": "idle.png", "canvas": [640, 640], "foot": [320, 616] },
    "actions": [
        {
            "id": "idle",
            "label": "待机",
            "path": "idle.webm",
            "canvas": [640, 640],
            "foot": [320, 616],
            "playback": "loop"
        }
    ]
}"#;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "tb-ji-motion-{}-{name}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn restores_imported_clips_as_one_shot_actions_after_the_manifest() {
    let temp = Temp::new("imports");
    let manifest = temp.0.join("actions.json");
    fs::write(&manifest, MANIFEST).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();

    catalog.load_imported(&temp.0.join("missing")).unwrap();
    assert_eq!(catalog.actions.len(), 1);

    let actions = temp.0.join("actions");
    fs::create_dir_all(&actions).unwrap();
    for file in ["b.webm", "A.WEBM", "skip.tmp", "notes.txt"] {
        fs::write(actions.join(file), b"stub").unwrap();
    }
    fs::create_dir(actions.join("nested.webm")).unwrap();
    catalog.load_imported(&actions).unwrap();

    assert_eq!(catalog.actions.len(), 3);
    let labels: Vec<&str> = catalog.actions[1..]
        .iter()
        .map(|action| action.label.as_str())
        .collect();
    assert_eq!(labels, vec!["A", "b"]);

    let idle_anchor = catalog.actions[catalog.idle].source.anchor(1024);
    assert_eq!((idle_anchor.x, idle_anchor.y), (512, 986));
    for index in 1..catalog.actions.len() {
        let action = &catalog.actions[index];
        assert!(action.playback == Playback::Once);
        assert_eq!(action.options.next, None);
        assert_eq!(action.source.canvas, [0, 0]);
        let anchor = action.source.anchor(1024);
        assert_eq!((anchor.x, anchor.y), (idle_anchor.x, idle_anchor.y));
        assert!(action.id.starts_with("imported:"));
        assert_eq!(catalog.after(index), catalog.idle);
    }
    let scaled = catalog.actions[1].source.anchor(256);
    assert_eq!((scaled.x, scaled.y), (128, 247));

    catalog.add_imported(PathBuf::from(" .webm"));
    assert_eq!(catalog.actions[3].label, IMPORTED_LABEL);
}

#[test]
fn recovers_an_interrupted_import_and_archives_orphan_settings() {
    let temp = Temp::new("recovery");
    let mut catalog = catalog(&temp);
    let clip = write_clip(&temp, "clip.webm");
    let sidecar = clip_options_path(&clip);
    let settings_bytes = r#"{"label":"保留"}"#.as_bytes();
    fs::write(&sidecar, settings_bytes).unwrap();
    let orphan = temp.0.join("gone.webm.json");
    let orphan_bytes = r#"{"label":"孤立"}"#.as_bytes();
    fs::write(&orphan, orphan_bytes).unwrap();
    let staging = temp.0.join(".action-pack-123-456-0");
    fs::create_dir(&staging).unwrap();
    fs::write(staging.join("partial.webm"), b"partial").unwrap();
    let removal = temp.0.join(".removed-123-0.tmp");
    fs::write(&removal, b"kept").unwrap();
    let draft = temp.0.join("clip.webm.json.123.0.tmp");
    fs::write(&draft, b"draft").unwrap();
    let staged_clip = temp.0.join("asset-456.tmp");
    fs::write(&staged_clip, b"staged").unwrap();

    catalog.load_imported(&temp.0).unwrap();

    assert_eq!(catalog.actions.len(), 2);
    assert_eq!(catalog.actions[1].label, "保留");
    assert_eq!(fs::read(&sidecar).unwrap(), settings_bytes);
    assert!(!orphan.exists());
    assert!(!staging.exists());
    assert!(!draft.exists());
    assert!(!staged_clip.exists());
    assert_eq!(fs::read(&removal).unwrap(), b"kept");

    let archived = fs::read_dir(temp.0.join(ORPHAN_SETTINGS))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(archived.len(), 1);
    assert!(archived[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with("gone.webm.json"));
    assert_eq!(fs::read(&archived[0]).unwrap(), orphan_bytes);
}

#[test]
fn imports_sidecars_and_uses_idle_when_a_successor_is_missing() {
    let temp = Temp::new("sidecars");
    let mut catalog = catalog(&temp);
    let first = write_clip(&temp, "first.WEBM");
    let malformed = write_clip(&temp, "malformed.webm");
    let missing = write_clip(&temp, "missing.webm");
    write_clip(&temp, "second.webm");

    let sidecar = clip_options_path(&first);
    assert_eq!(sidecar.file_name().unwrap(), "first.WEBM.json");
    fs::write(
        sidecar,
        r#"{"label":"自定义","foot":[0,1024],"scale":150,"no_mirror":true,"trigger":"sleep_start","weight":100,"next":"imported:second"}"#,
    )
    .unwrap();
    fs::write(clip_options_path(&malformed), r#"{"scale":151}"#).unwrap();
    fs::write(clip_options_path(&missing), r#"{"next":"imported:absent"}"#).unwrap();

    catalog.load_imported(&temp.0).unwrap();
    let action = &catalog.actions[1];
    assert_eq!(action.source.path, first);
    assert_eq!(action.id, "imported:first");
    assert_eq!(action.label, "自定义");
    let anchor = action.anchor(256);
    assert_eq!((anchor.x, anchor.y), (0, 256));
    assert_eq!(action.options.trigger, Trigger::SleepStart);
    assert_eq!(action.options.scale, 150);
    assert_eq!(action.options.weight, 100);
    assert!(action.options.no_mirror);
    assert_eq!(catalog.after(1), 4);
    assert_eq!(catalog.actions[2].options, ActionOptions::default());
    assert_eq!(
        catalog.actions[3].options.next.as_deref(),
        Some("imported:absent")
    );
    assert_eq!(catalog.after(3), catalog.idle);
}

#[test]
fn edits_persist_without_changing_id_and_reject_invalid_successors() {
    let temp = Temp::new("edits");
    let mut catalog = catalog(&temp);
    let first = write_clip(&temp, "first.webm");
    let second = write_clip(&temp, "second.webm");
    catalog.add_imported(first.clone());
    catalog.add_imported(second.clone());
    let options = ActionOptions {
        label: Some("新名称".into()),
        foot: Some([768, 800]),
        trigger: Trigger::Click,
        next: Some("imported:second".into()),
        ..ActionOptions::default()
    };
    catalog.update_imported(1, options.clone()).unwrap();
    let saved = fs::read(clip_options_path(&first)).unwrap();
    assert_eq!(
        serde_json::from_slice::<ActionOptions>(&saved).unwrap(),
        options
    );
    assert_eq!(catalog.actions[1].label, "新名称");
    assert_eq!(catalog.actions[1].id, "imported:first");
    let anchor = catalog.actions[1].anchor(256);
    assert_eq!((anchor.x, anchor.y), (192, 200));
    assert_eq!(catalog.after(1), 2);

    for id in ["imported:first", "imported:missing"] {
        let mut invalid = options.clone();
        invalid.next = Some(id.into());
        assert!(catalog.update_imported(1, invalid).is_err());
    }
    let cycle = ActionOptions {
        next: Some("imported:first".into()),
        ..ActionOptions::default()
    };
    assert!(catalog.update_imported(2, cycle).is_err());
    assert!(!clip_options_path(&second).exists());
    assert_eq!(fs::read(clip_options_path(&first)).unwrap(), saved);
    assert_eq!(catalog.after(1), 2);

    catalog
        .update_imported(1, ActionOptions::default())
        .unwrap();
    assert_eq!(load_options(&first), ActionOptions::default());
    assert_eq!(catalog.actions[1].label, "first");
    let anchor = catalog.actions[1].anchor(256);
    assert_eq!((anchor.x, anchor.y), (128, 247));
}

#[test]
fn unrelated_edits_survive_a_removed_deeper_successor() {
    let temp = Temp::new("removed-tail");
    let mut catalog = catalog(&temp);
    let first = write_clip(&temp, "a.webm");
    catalog.add_imported(first.clone());
    catalog.add_imported(write_clip(&temp, "b.webm"));
    catalog.add_imported(write_clip(&temp, "c.webm"));
    catalog
        .update_imported(
            1,
            ActionOptions {
                next: Some("imported:b".into()),
                ..ActionOptions::default()
            },
        )
        .unwrap();
    catalog
        .update_imported(
            2,
            ActionOptions {
                next: Some("imported:c".into()),
                ..ActionOptions::default()
            },
        )
        .unwrap();

    catalog.remove_imported(3).unwrap();
    assert_eq!(catalog.after(1), 2);
    assert_eq!(catalog.after(2), catalog.idle);

    // A still points at the existing b, so its own edge stays valid even
    // though b's existing edge now targets the removed c.
    let edited = ActionOptions {
        scale: 125,
        next: Some("imported:b".into()),
        ..ActionOptions::default()
    };
    catalog.update_imported(1, edited.clone()).unwrap();
    assert_eq!(catalog.actions[1].options, edited);
    assert_eq!(load_options(&first), edited);
    assert_eq!(catalog.after(1), 2);

    // A newly proposed successor that does not exist is still rejected.
    let missing = ActionOptions {
        scale: 130,
        next: Some("imported:c".into()),
        ..ActionOptions::default()
    };
    assert!(catalog.update_imported(1, missing).is_err());
    assert_eq!(catalog.actions[1].options, edited);
    assert_eq!(load_options(&first), edited);
    assert!(catalog
        .update_imported(
            2,
            ActionOptions {
                scale: 140,
                next: Some("imported:c".into()),
                ..ActionOptions::default()
            },
        )
        .is_err());

    // Reimporting the removed clip restores the original chain.
    catalog.add_imported(write_clip(&temp, "c.webm"));
    assert_eq!(catalog.after(2), 4);
}

#[test]
fn builtin_edits_survive_restart_and_keep_the_meal_chain() {
    let temp = Temp::new("builtin-edits");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let profile = temp.0.join("settings.json");
    let mut store = Store::open(profile.clone(), None).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();
    let wave = catalog.index_by_id("wave").unwrap();
    let meal = catalog.index_by_id("eat_in").unwrap();
    let options = ActionOptions {
        label: Some("试用挥手".into()),
        foot: Some([480, 950]),
        scale: 120,
        no_mirror: true,
        trigger: Trigger::Click,
        ..ActionOptions::default()
    };
    catalog
        .update_builtin(wave, options.clone(), &mut store)
        .unwrap();
    let mut bad = options.clone();
    bad.next = Some("wave".into());
    assert!(catalog.update_builtin(wave, bad, &mut store).is_err());

    fs::create_dir(sibling(&profile, ".tmp")).unwrap();
    let mut unsaved = options.clone();
    unsaved.scale = 130;
    assert!(catalog.update_builtin(wave, unsaved, &mut store).is_err());
    assert_eq!(catalog.actions[wave].options, options);
    assert_eq!(store.settings.builtin_actions["wave"], options);

    let store = Store::open(profile, None).unwrap();
    let mut restarted = Catalog::load(&manifest).unwrap();
    restarted
        .load_builtin_options(&store.settings.builtin_actions)
        .unwrap();
    assert_eq!(restarted.actions[wave].label, "试用挥手");
    assert_eq!(restarted.actions[wave].options, options);
    let eat = restarted.after(meal);
    let eat_out = restarted.after(eat);
    assert_eq!(restarted.actions[eat].id, "eat");
    assert_eq!(restarted.actions[eat_out].id, "eat_out");
    assert_eq!(restarted.after(eat_out), restarted.idle);
}

#[test]
fn enabled_settings_survive_restart_for_menu_actions_and_bound_clips() {
    let temp = Temp::new("action-enabled");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let profile = temp.0.join("settings.json");
    let mut store = Store::open(profile.clone(), None).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();
    let imported = write_clip(&temp, "custom.webm");
    catalog.add_imported(imported.clone());
    let wave = catalog.index_by_id("wave").unwrap();
    let custom = catalog.index_by_id("imported:custom").unwrap();
    let looping = catalog.bindings.sleep.unwrap()[1];
    assert!(catalog.actions[wave].listed() && catalog.actions[custom].listed());
    assert!(catalog.actions[looping].enabled());
    for clip in [wave, custom, looping] {
        catalog.set_enabled(clip, false, &mut store).unwrap();
    }

    let mut restarted = Catalog::load(&manifest).unwrap();
    let mut store = Store::open(profile, None).unwrap();
    let legacy = store
        .settings
        .builtin_actions
        .get_mut("sleep_loop")
        .unwrap();
    legacy.no_mirror = true;
    restarted
        .load_builtin_options(&store.settings.builtin_actions)
        .unwrap();
    restarted.add_imported(imported);
    for clip in [wave, custom, looping] {
        assert!(!restarted.actions[clip].enabled());
        restarted.set_enabled(clip, true, &mut store).unwrap();
    }
    assert!(restarted.actions[wave].listed() && restarted.actions[custom].listed());
    assert!(restarted.actions[looping].enabled());
    assert!(!restarted.actions[looping].listed());
    assert!(!restarted.actions[looping].options.no_mirror);
}

#[test]
fn legacy_sleep_duplicates_use_one_switch_and_keep_custom_media() {
    let temp = Temp::new("sleep-duplicates");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    for (file, bundled, label, trigger, next) in [
        (
            "sleep_in",
            "sleep_in",
            "入睡",
            Trigger::SleepStart,
            Some("imported:sleep_loop"),
        ),
        (
            "sleep_loop",
            "sleep_loop",
            "睡眠循环",
            Trigger::SleepLoop,
            Some("imported:sleep_out-2"),
        ),
        ("sleep_out-2", "sleep_out", "醒来", Trigger::SleepEnd, None),
    ] {
        let path = temp.0.join(format!("{file}.webm"));
        fs::copy(manifest.with_file_name(format!("{bundled}.webm")), &path).unwrap();
        save_options(
            &clip_options_path(&path),
            &ActionOptions {
                label: Some(label.into()),
                trigger,
                next: next.map(str::to_owned),
                no_mirror: true,
                ..ActionOptions::default()
            },
        )
        .unwrap();
    }
    let settings = BTreeMap::from([(
        "sleep_out".into(),
        ActionOptions {
            disabled: true,
            ..ActionOptions::default()
        },
    )]);
    let load = || {
        let mut catalog = Catalog::load(&manifest).unwrap();
        catalog.load_builtin_options(&settings).unwrap();
        catalog.load_imported(&temp.0).unwrap();
        catalog.reconcile_bundled_sleep(&settings).unwrap();
        catalog
    };
    let catalog = load();
    let wake = catalog.bindings.sleep.unwrap()[2];
    let old_start = catalog.index_by_id("imported:sleep_in").unwrap();
    let old_loop = catalog.index_by_id("imported:sleep_loop").unwrap();
    let old_wake = catalog.index_by_id("imported:sleep_out-2").unwrap();
    assert_eq!(catalog.after(old_start), old_loop);
    assert_eq!(catalog.after(old_loop), old_wake);
    assert_eq!(catalog.after(old_wake), catalog.idle);
    assert!(!catalog.actions[wake].enabled());
    assert!(!catalog.actions[old_wake].enabled());
    assert!(!catalog.actions[old_wake].listed());
    assert_eq!(catalog.action_switch_index(old_wake), wake);
    assert!(!catalog.actions[wake].options.no_mirror);
    assert!(crate::action_runtime::configured_sleep_clips(&catalog, |_| true).is_none());
    let mut catalog = catalog;
    let mut store = Store::open(temp.0.join("settings.json"), None).unwrap();
    catalog.set_enabled(wake, true, &mut store).unwrap();
    assert!(catalog.actions[old_wake].enabled());
    assert!(!catalog.actions[old_wake].listed());
    let path = temp.0.join("sleep_out-2.webm");
    let mut different = fs::read(&path).unwrap();
    different[0] ^= 1;
    fs::write(&path, different).unwrap();
    let custom = load();
    assert!(custom.actions[old_wake].listed());
    assert!(custom.actions[old_wake].options.no_mirror);
    assert_eq!(
        crate::action_runtime::configured_sleep_clips(&custom, |_| true).unwrap()[2],
        old_wake
    );
}

#[test]
fn draft_commit_rolls_back_existing_and_new_sidecars_on_settings_failure() {
    let temp = Temp::new("draft-rollback");
    let mut store = Store::open(temp.0.join("settings.json"), None).unwrap();
    let mut catalog = catalog(&temp);
    let first = write_clip(&temp, "one.webm");
    let second = write_clip(&temp, "two.webm");
    let old = br#"{"label":"original"}"#;
    fs::write(clip_options_path(&first), old).unwrap();
    catalog.add_imported(first.clone());
    catalog.add_imported(second.clone());
    fs::create_dir(sibling(store.path(), ".tmp")).unwrap();
    let options = ActionOptions {
        speed_percent: 150,
        ..Default::default()
    };
    assert!(catalog
        .save_drafts(
            vec![(0, options.clone()), (1, options.clone()), (2, options)],
            &mut store
        )
        .is_err());
    assert_eq!(fs::read(clip_options_path(&first)).unwrap(), old);
    assert!(!clip_options_path(&second).exists());
    assert_eq!(catalog.actions[1].label, "original");
    assert!(catalog
        .actions
        .iter()
        .all(|a| a.options.speed_percent == 100));
}

#[test]
fn draft_cycle_is_rejected_before_any_file_changes() {
    let temp = Temp::new("draft-cycle");
    let mut store = Store::open(temp.0.join("settings.json"), None).unwrap();
    let mut catalog = catalog(&temp);
    catalog.add_imported(write_clip(&temp, "first.webm"));
    catalog.add_imported(write_clip(&temp, "second.webm"));
    let link = |id: &str| ActionOptions {
        next: Some(id.into()),
        ..Default::default()
    };
    let result = catalog.save_drafts(
        vec![(1, link("imported:second")), (2, link("imported:first"))],
        &mut store,
    );
    assert!(result.unwrap_err().to_string().contains("循环"));
    for a in &catalog.actions[1..] {
        assert_eq!(a.options.next, None);
        assert!(!clip_options_path(&a.source.path).exists());
    }
}

#[test]
fn failed_sidecar_write_leaves_the_action_unchanged() {
    let temp = Temp::new("failed-write");
    let mut catalog = catalog(&temp);
    let clip = write_clip(&temp, "clip.webm");
    catalog.add_imported(clip.clone());
    fs::create_dir(clip_options_path(&clip)).unwrap();
    let options = ActionOptions {
        label: Some("新名称".into()),
        ..ActionOptions::default()
    };
    assert!(catalog.update_imported(1, options).is_err());
    assert_eq!(catalog.actions[1].label, "clip");
    assert_eq!(catalog.actions[1].options, ActionOptions::default());
}

#[test]
fn removal_preserves_indices_and_skips_removed_successors() {
    let temp = Temp::new("removal");
    let mut catalog = catalog(&temp);
    let first = write_clip(&temp, "first.webm");
    let second = write_clip(&temp, "second.webm");
    catalog.add_imported(first);
    catalog.add_imported(second.clone());
    catalog
        .update_imported(2, ActionOptions::default())
        .unwrap();
    let chain = ActionOptions {
        next: Some("imported:second".into()),
        ..ActionOptions::default()
    };
    catalog.update_imported(1, chain.clone()).unwrap();
    assert_eq!(catalog.after(1), 2);

    catalog.remove_imported(2).unwrap();
    assert!(!second.exists());
    assert!(!clip_options_path(&second).exists());
    assert!(catalog.actions[2].removed);
    assert_eq!(catalog.after(1), catalog.idle);
    assert!(catalog.update_imported(1, chain).is_err());
    assert!(catalog
        .update_imported(2, ActionOptions::default())
        .is_err());

    catalog.add_imported(write_clip(&temp, "second.webm"));
    assert_eq!(catalog.after(1), 3);
    catalog.remove_imported(3).unwrap();
}

#[test]
fn failed_removal_keeps_the_video_and_sidecar_until_retry() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = Temp::new("locked-removal");
    let mut catalog = catalog(&temp);
    let clip = write_clip(&temp, "locked.webm");
    let sidecar = clip_options_path(&clip);
    let settings = br#"{"scale":125}"#;
    fs::write(&sidecar, settings).unwrap();
    catalog.add_imported(clip.clone());

    for path in [&sidecar, &clip] {
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .unwrap();
        assert!(catalog.remove_imported(1).is_err());
        assert!(catalog.actions[1].editable());
        assert!(clip.is_file());
        assert_eq!(fs::read(&sidecar).unwrap(), settings);
        drop(lock);
    }

    catalog.remove_imported(1).unwrap();
    assert!(!clip.exists() && !sidecar.exists());
}

#[test]
fn removal_succeeds_when_the_clip_already_disappeared() {
    let temp = Temp::new("vanished-clip-removal");
    let mut catalog = catalog(&temp);
    let clip = write_clip(&temp, "vanished.webm");
    let sidecar = clip_options_path(&clip);
    fs::write(&sidecar, br#"{"scale":125}"#).unwrap();
    catalog.add_imported(clip.clone());
    fs::remove_file(&clip).unwrap();

    catalog.remove_imported(1).unwrap();

    assert!(catalog.actions[1].removed);
    assert!(!catalog.actions[1].editable());
    assert!(catalog.index_by_id("imported:vanished").is_none());
    assert!(!sidecar.exists());
    let leftovers = fs::read_dir(&temp.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".removed-"))
        .collect::<Vec<_>>();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn manifest_can_chain_through_hidden_actions() {
    let temp = Temp::new("hidden-chain");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["actions"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "entry", "label": "Entry", "path": "entry.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "next": "leg"
        }),
        serde_json::json!({
            "id": "leg", "label": "Leg", "path": "leg.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "hidden": true
        }),
    ]);
    let catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    assert_eq!(catalog.bindings, Bindings::default());
    assert!(!catalog.actions[1].hidden);
    assert!(catalog.actions[2].hidden);
    assert_eq!(catalog.after(1), 2);
    assert_eq!(catalog.after(2), catalog.idle);
}

#[test]
fn drag_clips_are_rejected_in_authored_and_user_edited_chains() {
    let temp = Temp::new("drag-successors");
    let mut manifest = manifest_with_bindings();
    manifest["actions"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "entry", "label": "Entry", "path": "entry.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "next": "leg"
        }),
        serde_json::json!({
            "id": "leg", "label": "Leg", "path": "leg.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "hidden": true
        }),
    ]);
    let mut catalog =
        Catalog::resolve(serde_json::from_value(manifest.clone()).unwrap(), &temp.0).unwrap();
    let entry = catalog.index_by_id("entry").unwrap();
    let leg = catalog.index_by_id("leg").unwrap();
    let mut store = Store::open(temp.0.join("settings.json"), None).unwrap();
    let imported = write_clip(&temp, "imported.webm");
    catalog.add_imported(imported.clone());
    let imported_index = catalog.index_by_id("imported:imported").unwrap();
    for id in ["drag_in", "drag", "drag_out"] {
        let message = format!("拖拽动作不能作为后续动作：{id}");
        manifest["actions"][leg]["next"] = serde_json::json!(id);
        let authored = serde_json::from_value(manifest.clone()).unwrap();
        assert_eq!(Catalog::resolve(authored, &temp.0).err().unwrap(), message);

        let options = ActionOptions {
            label: Some("Edited".into()),
            next: Some(id.into()),
            ..ActionOptions::default()
        };
        let error = catalog
            .update_builtin(entry, options.clone(), &mut store)
            .unwrap_err();
        assert!(error.to_string().contains(&message));
        let error = catalog
            .save_drafts(vec![(imported_index, options)], &mut store)
            .unwrap_err();
        assert!(error.to_string().contains(&message));
    }
    assert_eq!(catalog.after(entry), leg);
    assert!(store.settings.builtin_actions.is_empty());
    assert!(!clip_options_path(&imported).exists());
}

#[test]
fn legacy_drag_successors_are_dropped_without_losing_other_saved_options() {
    let temp = Temp::new("legacy-drag-successors");
    let mut manifest = manifest_with_bindings();
    manifest["actions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "wave", "label": "Wave", "path": "wave.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "scale": 125
        }));
    let mut catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    let settings = BTreeMap::from([(
        "wave".into(),
        serde_json::from_str(r#"{"label":"Saved wave","next":"drag_in"}"#).unwrap(),
    )]);
    catalog.load_builtin_options(&settings).unwrap();
    let wave = catalog.index_by_id("wave").unwrap();
    assert_eq!(catalog.after(wave), catalog.idle);
    assert_eq!(catalog.actions[wave].label, "Saved wave");
    assert_eq!(catalog.actions[wave].options.scale, 125);

    let clip = write_clip(&temp, "old.webm");
    let sidecar = clip_options_path(&clip);
    let bytes = br#"{"label":"Saved clip","scale":120,"next":"drag_out"}"#;
    fs::write(&sidecar, bytes).unwrap();
    let error = catalog.clone().validate_imports([clip]).unwrap_err();
    assert!(error.contains("拖拽动作不能作为后续动作：drag_out"));
    catalog.load_imported(&temp.0).unwrap();
    let imported = catalog.index_by_id("imported:old").unwrap();
    assert_eq!(catalog.after(imported), catalog.idle);
    assert_eq!(catalog.actions[imported].label, "Saved clip");
    assert_eq!(catalog.actions[imported].options.scale, 120);
    assert_eq!(fs::read(&sidecar).unwrap(), bytes);
}

#[test]
fn resolves_animation_bindings_to_action_indices() {
    let temp = Temp::new("bindings");
    let manifest = serde_json::from_value(manifest_with_bindings()).unwrap();
    let catalog = Catalog::resolve(manifest, &temp.0).unwrap();
    assert_eq!(
        catalog.bindings,
        Bindings {
            sleep: Some([1, 2, 3]),
            wander: Some(4),
            drag: Some(5),
            drag_transition: Some([8, 9]),
            work_done: Some(6),
            impact: Some(7),
        }
    );
    assert!(!catalog.actions[6].hidden);
    assert!(!catalog.actions[7].hidden);
}

#[test]
fn legacy_drag_binding_does_not_need_transitions() {
    let temp = Temp::new("legacy-drag");
    let mut manifest = manifest_with_bindings();
    manifest["bindings"]
        .as_object_mut()
        .unwrap()
        .remove("drag_transition");
    manifest["actions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "wave", "label": "Wave", "path": "wave.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "next": "drag_in"
        }));
    let catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    assert_eq!(catalog.bindings.drag, Some(5));
    assert_eq!(catalog.bindings.drag_transition, None);
    let wave = catalog.index_by_id("wave").unwrap();
    let unbound = catalog.index_by_id("drag_in").unwrap();
    assert_eq!(catalog.after(wave), unbound);
}

#[test]
fn impact_binding_accepts_a_hidden_one_shot_action() {
    let temp = Temp::new("impact-hidden");
    let mut manifest = manifest_with_bindings();
    manifest["actions"][7]["hidden"] = serde_json::json!(true);
    let catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    assert_eq!(catalog.bindings.impact, Some(7));
}

#[test]
fn rejects_invalid_animation_binding_targets() {
    let temp = Temp::new("invalid-bindings");
    let valid = manifest_with_bindings();
    for (pointer, value, expected) in [
        (
            "/bindings/wander",
            serde_json::json!("missing"),
            "bindings.wander: unknown action ID missing",
        ),
        (
            "/bindings/drag",
            serde_json::json!("idle"),
            "bindings.drag: idle is the idle action",
        ),
        (
            "/actions/2/playback",
            serde_json::json!("once"),
            "bindings.sleep.loop: hold must use playback loop",
        ),
        (
            "/actions/6/playback",
            serde_json::json!("loop"),
            "bindings.work_done: done must use playback once",
        ),
        (
            "/actions/5/hidden",
            serde_json::json!(false),
            "bindings.drag: drag requires hidden: true",
        ),
        (
            "/bindings/drag",
            serde_json::json!("wander"),
            "bindings.drag: wander is already bound to wander",
        ),
        (
            "/bindings/impact",
            serde_json::json!("idle"),
            "bindings.impact: idle is the idle action",
        ),
        (
            "/actions/7/playback",
            serde_json::json!("loop"),
            "bindings.impact: hit must use playback once",
        ),
        (
            "/bindings/impact",
            serde_json::json!("done"),
            "bindings.impact: done is already bound to work_done",
        ),
        (
            "/bindings/drag",
            serde_json::Value::Null,
            "bindings.drag_transition requires bindings.drag",
        ),
        (
            "/bindings/drag_transition/start",
            serde_json::json!("missing"),
            "bindings.drag_transition.start: unknown action ID missing",
        ),
        (
            "/actions/8/playback",
            serde_json::json!("loop"),
            "bindings.drag_transition.start: drag_in must use playback once",
        ),
        (
            "/actions/9/hidden",
            serde_json::json!(false),
            "bindings.drag_transition.end: drag_out requires hidden: true",
        ),
        (
            "/bindings/drag_transition/end",
            serde_json::json!("drag_in"),
            "bindings.drag_transition.end: drag_in is already bound to drag_transition.start",
        ),
        (
            "/bindings/drag_transition/start",
            serde_json::json!("start"),
            "bindings.drag_transition.start: start is already bound to sleep.start",
        ),
        (
            "/bindings/impact",
            serde_json::json!("drag_out"),
            "bindings.impact: drag_out is already bound to drag_transition.end",
        ),
    ] {
        let mut manifest = valid.clone();
        *manifest.pointer_mut(pointer).unwrap() = value;
        let manifest = serde_json::from_value(manifest).unwrap();
        assert_eq!(Catalog::resolve(manifest, &temp.0).err().unwrap(), expected);
    }

    for (index, id) in [(6, "done"), (7, "hit"), (8, "drag_in"), (9, "drag_out")] {
        let mut manifest = valid.clone();
        manifest["actions"][index]["next"] = serde_json::json!("idle");
        let manifest = serde_json::from_value(manifest).unwrap();
        assert_eq!(
            Catalog::resolve(manifest, &temp.0).err().unwrap(),
            format!("{id}: a bound action cannot define next")
        );
    }
}

#[test]
fn rejects_unknown_binding_keys_and_incomplete_transitions() {
    let valid = manifest_with_bindings();
    let mut manifest = valid.clone();
    manifest["bindings"]["walk"] = serde_json::json!("wander");
    assert!(serde_json::from_value::<Manifest>(manifest).is_err());

    let mut manifest = valid.clone();
    manifest["bindings"]["sleep"]["hold"] = serde_json::json!("hold");
    assert!(serde_json::from_value::<Manifest>(manifest).is_err());

    let mut manifest = valid.clone();
    manifest["bindings"]["drag_transition"]["loop"] = serde_json::json!("drag");
    assert!(serde_json::from_value::<Manifest>(manifest).is_err());

    for binding in ["sleep", "drag_transition"] {
        let mut manifest = valid.clone();
        manifest["bindings"][binding]
            .as_object_mut()
            .unwrap()
            .remove("end");
        assert!(serde_json::from_value::<Manifest>(manifest).is_err());
    }
}

#[test]
fn manifest_trigger_defaults_yield_to_saved_options() {
    let temp = Temp::new("manifest-triggers");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["actions"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "nap", "label": "Nap", "path": "nap.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "trigger": "idle"
        }),
        serde_json::json!({
            "id": "wave", "label": "Wave", "path": "wave.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once"
        }),
    ]);
    let mut catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    assert_eq!(catalog.actions[1].options.trigger, Trigger::Idle);
    assert_eq!(catalog.actions[2].options.trigger, Trigger::Manual);

    let settings = BTreeMap::from([(
        "nap".to_owned(),
        ActionOptions {
            trigger: Trigger::Click,
            ..ActionOptions::default()
        },
    )]);
    catalog.load_builtin_options(&settings).unwrap();
    assert_eq!(catalog.actions[1].options.trigger, Trigger::Click);
    assert_eq!(catalog.actions[2].options.trigger, Trigger::Manual);
}

#[test]
fn click_idle_includes_single_categories_and_toggles_without_touching_sleep() {
    for trigger in [
        Trigger::Manual,
        Trigger::Click,
        Trigger::Idle,
        Trigger::ClickIdle,
        Trigger::SleepStart,
        Trigger::SleepLoop,
        Trigger::SleepEnd,
    ] {
        assert!(trigger.includes(trigger));
        assert_eq!(
            trigger.is_sleep(),
            matches!(
                trigger,
                Trigger::SleepStart | Trigger::SleepLoop | Trigger::SleepEnd
            )
        );
    }
    assert!(Trigger::ClickIdle.includes(Trigger::Click));
    assert!(Trigger::ClickIdle.includes(Trigger::Idle));
    assert!(!Trigger::Click.includes(Trigger::ClickIdle));
    assert!(!Trigger::Idle.includes(Trigger::ClickIdle));
    assert!(!Trigger::Manual.includes(Trigger::Click));
    assert!(!Trigger::Click.includes(Trigger::SleepStart));
    assert!(!Trigger::ClickIdle.includes(Trigger::Manual));

    assert_eq!(Trigger::Manual.toggle(Trigger::Click), Trigger::Click);
    assert_eq!(Trigger::Click.toggle(Trigger::Idle), Trigger::ClickIdle);
    assert_eq!(Trigger::Idle.toggle(Trigger::Click), Trigger::ClickIdle);
    assert_eq!(Trigger::ClickIdle.toggle(Trigger::Click), Trigger::Idle);
    assert_eq!(Trigger::ClickIdle.toggle(Trigger::Idle), Trigger::Click);
    assert_eq!(Trigger::Click.toggle(Trigger::Click), Trigger::Manual);
    assert_eq!(Trigger::Click.toggle(Trigger::SleepStart), Trigger::Click);
    for sleep in [Trigger::SleepStart, Trigger::SleepLoop, Trigger::SleepEnd] {
        assert_eq!(sleep.toggle(Trigger::Click), sleep);
        assert_eq!(sleep.toggle(Trigger::ClickIdle), sleep);
    }
}

#[test]
fn manifest_accepts_click_idle_and_it_round_trips_through_options() {
    let temp = Temp::new("click-idle");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["actions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "nap", "label": "Nap", "path": "nap.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "trigger": "click_idle"
        }));
    let catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    assert_eq!(catalog.actions[1].options.trigger, Trigger::ClickIdle);

    let options = ActionOptions {
        trigger: Trigger::ClickIdle,
        ..ActionOptions::default()
    };
    let saved = serde_json::to_string(&options).unwrap();
    assert!(saved.contains(r#""trigger":"click_idle""#), "{saved}");
    assert_eq!(
        serde_json::from_str::<ActionOptions>(&saved).unwrap(),
        options
    );
    assert_eq!(
        serde_json::from_str::<Trigger>(r#""click_idle""#).unwrap(),
        Trigger::ClickIdle
    );
    assert_eq!(
        serde_json::to_string(&Trigger::ClickIdle).unwrap(),
        r#""click_idle""#
    );
}

#[test]
fn rejects_illegal_manifest_trigger_defaults() {
    let temp = Temp::new("invalid-trigger-defaults");
    for (playback, hidden, trigger, expected) in [
        ("loop", false, "idle", "looping clip"),
        ("loop", false, "click", "looping clip"),
        ("loop", false, "click_idle", "looping clip"),
        (
            "once",
            false,
            "sleep_end",
            "manual, click, idle or click_idle",
        ),
        ("once", true, "idle", "hidden clip"),
        ("once", true, "click_idle", "hidden clip"),
    ] {
        let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
        let actions = manifest["actions"].as_array_mut().unwrap();
        actions.push(serde_json::json!({
            "id": "nap", "label": "Nap", "path": "nap.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": playback, "trigger": trigger, "hidden": hidden
        }));
        let manifest = serde_json::from_value(manifest).unwrap();
        let error = Catalog::resolve(manifest, &temp.0).err().unwrap();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn manifest_scale_defaults_to_a_hundred_and_validates_explicit_values() {
    let temp = Temp::new("manifest-scale");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    assert_eq!(catalog(&temp).actions[0].options.scale, 100);
    for scale in [50, 150] {
        manifest["actions"][0]["scale"] = serde_json::json!(scale);
        let catalog =
            Catalog::resolve(serde_json::from_value(manifest.clone()).unwrap(), &temp.0).unwrap();
        assert_eq!(catalog.actions[0].options.scale, scale);
    }
    for scale in [49, 151] {
        manifest["actions"][0]["scale"] = serde_json::json!(scale);
        let error = Catalog::resolve(serde_json::from_value(manifest.clone()).unwrap(), &temp.0)
            .err()
            .unwrap();
        assert_eq!(error, "idle: 动作缩放必须在 50% 到 150% 之间");
    }
}

#[test]
fn speed_defaults_to_a_hundred_and_stays_out_of_saved_options() {
    let legacy: ActionOptions = serde_json::from_str(r#"{"scale":120}"#).unwrap();
    assert_eq!(legacy.speed_percent, 100);

    let default = serde_json::to_value(ActionOptions::default()).unwrap();
    assert!(default.get("speed_percent").is_none(), "{default}");
    let fast = serde_json::to_value(ActionOptions {
        speed_percent: 150,
        ..ActionOptions::default()
    })
    .unwrap();
    assert_eq!(fast["speed_percent"], 150);
    assert_eq!(
        serde_json::from_value::<ActionOptions>(fast)
            .unwrap()
            .speed_percent,
        150
    );
}

#[test]
fn speed_validation_accepts_only_the_supported_range() {
    for speed in [50, 100, 200] {
        ActionOptions {
            speed_percent: speed,
            ..ActionOptions::default()
        }
        .validate()
        .unwrap();
    }
    for speed in [0, 49, 201, u16::MAX] {
        assert_eq!(
            ActionOptions {
                speed_percent: speed,
                ..ActionOptions::default()
            }
            .validate()
            .unwrap_err(),
            "动作倍速必须在 50% 到 200% 之间"
        );
    }
}

#[test]
fn playback_duration_follows_the_speed_percentage() {
    let authored = Duration::from_millis(2400);
    assert_eq!(playback_duration(authored, 100), authored);
    assert_eq!(
        playback_duration(authored, 200),
        Duration::from_millis(1200)
    );
    assert_eq!(playback_duration(authored, 50), Duration::from_millis(4800));
    assert_eq!(
        playback_duration(authored, 150),
        Duration::from_millis(1600)
    );
}

#[test]
fn special_builtin_speeds_survive_restart() {
    let temp = Temp::new("builtin-speed");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let profile = temp.0.join("settings.json");
    let mut store = Store::open(profile.clone(), None).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();
    let idle = catalog.idle;
    let hidden_once = catalog.index_by_id("eat").unwrap();
    let looping = catalog.bindings.sleep.unwrap()[1];
    let speeds = [(idle, 120), (hidden_once, 50), (looping, 175)];
    for &(index, speed) in &speeds {
        assert!(!catalog.actions[index].editable());
        catalog.set_speed(index, speed, &mut store).unwrap();
        assert_eq!(catalog.actions[index].options.speed_percent, speed);
        assert_eq!(
            store.settings.builtin_actions[&catalog.actions[index].id].speed_percent,
            speed
        );
    }

    assert!(catalog.set_speed(looping, 201, &mut store).is_err());
    assert_eq!(catalog.actions[looping].options.speed_percent, 175);
    assert_eq!(
        store.settings.builtin_actions[&catalog.actions[looping].id].speed_percent,
        175
    );

    let store = Store::open(profile.clone(), None).unwrap();
    let mut restarted = Catalog::load(&manifest).unwrap();
    restarted
        .load_builtin_options(&store.settings.builtin_actions)
        .unwrap();
    for &(index, speed) in &speeds {
        assert_eq!(restarted.actions[index].options.speed_percent, speed);
    }

    let mut store = Store::open(profile, None).unwrap();
    store
        .settings
        .builtin_actions
        .get_mut("sleep_loop")
        .unwrap()
        .speed_percent = 0;
    let mut rejected = Catalog::load(&manifest).unwrap();
    let error = rejected
        .load_builtin_options(&store.settings.builtin_actions)
        .unwrap_err();
    assert!(error.contains("动作倍速"), "{error}");
}

#[test]
fn imported_speed_round_trips_and_rejects_out_of_range_values() {
    let temp = Temp::new("import-speed");
    let mut catalog = catalog(&temp);
    let clip = write_clip(&temp, "fast.webm");
    catalog.add_imported(clip.clone());
    let options = ActionOptions {
        speed_percent: 200,
        ..ActionOptions::default()
    };
    catalog.update_imported(1, options.clone()).unwrap();
    assert_eq!(load_options(&clip), options);
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(clip_options_path(&clip)).unwrap()).unwrap();
    assert_eq!(saved["speed_percent"], 200);

    assert!(catalog
        .update_imported(
            1,
            ActionOptions {
                speed_percent: 49,
                ..ActionOptions::default()
            },
        )
        .is_err());
    assert_eq!(catalog.actions[1].options, options);
    assert_eq!(load_options(&clip), options);
}

#[test]
fn categories_are_ordered_labeled_and_default_to_daily() {
    assert_eq!(Category::default(), Category::Daily);
    assert_eq!(
        Category::ALL,
        [
            Category::Daily,
            Category::Play,
            Category::Food,
            Category::Mood,
            Category::Work,
            Category::Season,
        ]
    );
    assert_eq!(
        Category::ALL.map(Category::label),
        ["日常", "玩耍", "饮食", "心情", "工作", "季节"]
    );
}

#[test]
fn periods_are_ordered_labeled_and_match_their_hours() {
    assert_eq!(Period::default(), Period::Any);
    assert_eq!(
        Period::ALL,
        [
            Period::Any,
            Period::EarlyMorning,
            Period::Morning,
            Period::Noon,
            Period::Afternoon,
            Period::Evening,
            Period::Night,
        ]
    );
    assert_eq!(
        Period::ALL.map(Period::label),
        [
            "不限",
            "清晨 05:00–09:00",
            "上午 09:00–12:00",
            "午间 12:00–14:00",
            "下午 14:00–18:00",
            "晚间 18:00–23:00",
            "深夜 23:00–05:00",
        ]
    );

    let boundaries = [
        (0, Period::Night),
        (4, Period::Night),
        (5, Period::EarlyMorning),
        (8, Period::EarlyMorning),
        (9, Period::Morning),
        (11, Period::Morning),
        (12, Period::Noon),
        (13, Period::Noon),
        (14, Period::Afternoon),
        (17, Period::Afternoon),
        (18, Period::Evening),
        (22, Period::Evening),
        (23, Period::Night),
    ];
    for (hour, period) in boundaries {
        for candidate in Period::ALL {
            assert_eq!(
                candidate.matches(hour),
                candidate == Period::Any || candidate == period,
                "{candidate:?} at {hour}"
            );
        }
    }
}

#[test]
fn festivals_are_ordered_labeled_and_match_single_days() {
    assert_eq!(Festival::default(), Festival::Any);
    assert_eq!(
        Festival::ALL,
        [
            Festival::Any,
            Festival::NewYear,
            Festival::Valentines,
            Festival::LaborDay,
            Festival::ChildrensDay,
            Festival::NationalDay,
            Festival::Halloween,
            Festival::Christmas,
        ]
    );
    assert_eq!(
        Festival::ALL.map(Festival::label),
        [
            "不限",
            "元旦 01-01",
            "情人节 02-14",
            "劳动节 05-01",
            "儿童节 06-01",
            "国庆节 10-01",
            "万圣节 10-31",
            "圣诞节 12-25",
        ]
    );

    let days = [
        (Festival::NewYear, 1, 1),
        (Festival::Valentines, 2, 14),
        (Festival::LaborDay, 5, 1),
        (Festival::ChildrensDay, 6, 1),
        (Festival::NationalDay, 10, 1),
        (Festival::Halloween, 10, 31),
        (Festival::Christmas, 12, 25),
    ];
    for (festival, month, day) in days {
        assert!(festival.matches(month, day), "{festival:?}");
        assert!(!festival.matches(month, day + 1), "{festival:?}");
        assert!(!festival.matches(month + 1, day), "{festival:?}");
        assert!(!festival.matches(month, 0), "{festival:?}");
        assert!(!festival.matches(0, day), "{festival:?}");
        assert!(Festival::Any.matches(month, day));
    }
}

#[test]
fn period_and_festival_default_for_old_options_and_round_trip() {
    let legacy: ActionOptions = serde_json::from_str(r#"{"scale":125}"#).unwrap();
    assert_eq!(legacy.period, Period::Any);
    assert_eq!(legacy.festival, Festival::Any);
    assert_eq!(legacy.legacy_fields, [true, true, true]);

    let saved = serde_json::to_value(ActionOptions::default()).unwrap();
    assert_eq!(saved["period"], "any");
    assert_eq!(saved["festival"], "any");

    let options = ActionOptions {
        period: Period::Night,
        festival: Festival::Christmas,
        ..ActionOptions::default()
    };
    let saved = serde_json::to_string(&options).unwrap();
    assert!(saved.contains(r#""period":"night""#), "{saved}");
    assert!(saved.contains(r#""festival":"christmas""#), "{saved}");
    assert_eq!(
        serde_json::from_str::<ActionOptions>(&saved).unwrap(),
        options
    );

    assert_eq!(
        Period::ALL.map(|period| serde_json::to_string(&period).unwrap()),
        [
            r#""any""#,
            r#""early_morning""#,
            r#""morning""#,
            r#""noon""#,
            r#""afternoon""#,
            r#""evening""#,
            r#""night""#,
        ]
        .map(|wire| wire.to_owned())
    );
    assert_eq!(
        Festival::ALL.map(|festival| serde_json::to_string(&festival).unwrap()),
        [
            r#""any""#,
            r#""new_year""#,
            r#""valentines""#,
            r#""labor_day""#,
            r#""childrens_day""#,
            r#""national_day""#,
            r#""halloween""#,
            r#""christmas""#,
        ]
        .map(|wire| wire.to_owned())
    );
    for period in Period::ALL {
        let saved = serde_json::to_string(&period).unwrap();
        assert_eq!(serde_json::from_str::<Period>(&saved).unwrap(), period);
    }
    for festival in Festival::ALL {
        let saved = serde_json::to_string(&festival).unwrap();
        assert_eq!(serde_json::from_str::<Festival>(&saved).unwrap(), festival);
    }
}

#[test]
fn legacy_action_options_default_the_new_fields_while_new_saves_write_them() {
    let legacy: ActionOptions = serde_json::from_str(r#"{"scale":125}"#).unwrap();
    assert_eq!(legacy.category, Category::Daily);
    assert!(!legacy.autonomous);
    assert_eq!(legacy.cooldown_seconds, 0);
    assert_eq!(legacy.legacy_fields, [true, true, true]);
    // Re-saving a legacy value before the catalog merge must leave the
    // fields absent, so a later manifest change is still inherited.
    let preserved = serde_json::to_value(&legacy).unwrap();
    assert!(preserved.get("category").is_none());
    assert!(preserved.get("autonomous").is_none());
    assert!(preserved.get("cooldown_seconds").is_none());
    assert_eq!(preserved["scale"], 125);

    let explicit: ActionOptions =
        serde_json::from_str(r#"{"category":"work","autonomous":false,"cooldown_seconds":3600}"#)
            .unwrap();
    assert_eq!(explicit.category, Category::Work);
    assert!(!explicit.autonomous);
    assert_eq!(explicit.cooldown_seconds, 3600);
    assert_eq!(explicit.legacy_fields, [false, false, false]);

    // Explicit values, including defaults such as `autonomous: false`, are
    // always written so a user's cancellation outlives a settings reload.
    let saved = serde_json::to_value(ActionOptions::default()).unwrap();
    assert_eq!(saved["category"], "daily");
    assert_eq!(saved["autonomous"], false);
    assert_eq!(saved["cooldown_seconds"], 0);
    assert_eq!(saved["scale"], 100);
    assert!(saved.get("legacy_fields").is_none());
    assert!(serde_json::from_str::<ActionOptions>(r#"{"scale":null}"#).is_err());

    let mut merged = legacy;
    merged.inherit_missing(&ActionOptions {
        category: Category::Work,
        autonomous: true,
        cooldown_seconds: 300,
        ..ActionOptions::default()
    });
    let saved = serde_json::to_value(&merged).unwrap();
    assert_eq!(saved["category"], "work");
    assert_eq!(saved["autonomous"], true);
    assert_eq!(saved["cooldown_seconds"], 300);
}

#[test]
fn cooldown_validation_accepts_only_the_supported_range() {
    for cooldown in [0, 1, 3600] {
        ActionOptions {
            cooldown_seconds: cooldown,
            ..ActionOptions::default()
        }
        .validate()
        .unwrap();
    }
    for cooldown in [3601, u16::MAX] {
        assert_eq!(
            ActionOptions {
                cooldown_seconds: cooldown,
                ..ActionOptions::default()
            }
            .validate()
            .unwrap_err(),
            "自主冷却必须在 0 到 3600 秒之间"
        );
    }
}

#[test]
fn manifest_defaults_only_the_listed_actions_to_autonomous() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let catalog = Catalog::load(&manifest).unwrap();
    let categories = [
        ("idle", Category::Daily),
        ("wave", Category::Daily),
        ("eat_in", Category::Food),
        ("eat", Category::Food),
        ("eat_out", Category::Food),
        ("nod", Category::Daily),
        ("blink_smile", Category::Daily),
        ("daydream", Category::Mood),
        ("work_done_wave", Category::Work),
        ("stretch", Category::Mood),
        ("look_around", Category::Play),
        ("curtsy", Category::Daily),
        ("nap", Category::Mood),
        ("march", Category::Play),
        ("happy_jump", Category::Play),
        ("shy", Category::Play),
        ("sleep_in", Category::Daily),
        ("sleep_loop", Category::Daily),
        ("sleep_out", Category::Daily),
        ("pout", Category::Play),
        ("bubbles", Category::Play),
        ("turn", Category::Daily),
        ("star_jump", Category::Play),
        ("crouch", Category::Mood),
        ("knock", Category::Play),
        ("cube", Category::Play),
        ("drag_in", Category::Daily),
        ("drag_loop", Category::Daily),
        ("drag_out", Category::Daily),
        ("walk_right_in", Category::Daily),
        ("walk_right_loop", Category::Daily),
        ("walk_right_out", Category::Daily),
        ("walk_left_in", Category::Daily),
        ("walk_left_loop", Category::Daily),
        ("walk_left_out", Category::Daily),
        ("toy_car", Category::Play),
        ("game_rage", Category::Play),
        ("startled", Category::Mood),
        ("sneak_snack", Category::Food),
        ("toe_tap", Category::Daily),
        ("yawn", Category::Mood),
        ("doze_startle", Category::Mood),
        ("crab_step", Category::Play),
        ("hum", Category::Daily),
        ("palm_glow", Category::Play),
        ("thinking", Category::Work),
        ("mirror", Category::Daily),
        ("spin_dance", Category::Play),
        ("cute_dance", Category::Play),
        ("run_left", Category::Play),
        ("violin", Category::Play),
        ("water_blaster", Category::Play),
    ];
    for (id, category) in categories {
        let index = catalog.index_by_id(id).unwrap();
        assert_eq!(catalog.actions[index].options.category, category, "{id}");
    }
    for (id, scale) in [("bubbles", 112), ("star_jump", 125)] {
        let index = catalog.index_by_id(id).unwrap();
        assert_eq!(catalog.actions[index].options.scale, scale, "{id}");
    }
    assert_eq!(catalog.bindings.drag, catalog.index_by_id("drag_loop"));
    assert_eq!(
        catalog.bindings.drag_transition,
        Some([
            catalog.index_by_id("drag_in").unwrap(),
            catalog.index_by_id("drag_out").unwrap(),
        ])
    );
    let autonomous: Vec<&str> = catalog
        .actions
        .iter()
        .filter(|action| action.options.autonomous)
        .map(|action| action.id.as_str())
        .collect();
    assert_eq!(
        autonomous,
        [
            "nod",
            "blink_smile",
            "daydream",
            "stretch",
            "look_around",
            "nap",
            "march",
            "bubbles",
            "turn",
            "crouch",
            "cube",
            "toy_car",
            "sneak_snack",
            "toe_tap",
            "yawn",
            "doze_startle",
            "crab_step",
            "hum",
            "thinking",
            "mirror",
        ]
    );
    for (id, trigger, autonomous) in [
        ("toy_car", Trigger::Idle, true),
        ("game_rage", Trigger::Click, false),
        ("startled", Trigger::Click, false),
        ("sneak_snack", Trigger::Idle, true),
        ("toe_tap", Trigger::Idle, true),
        ("yawn", Trigger::Idle, true),
        ("doze_startle", Trigger::Idle, true),
        ("crab_step", Trigger::Idle, true),
        ("hum", Trigger::Idle, true),
        ("palm_glow", Trigger::Click, false),
        ("thinking", Trigger::Idle, true),
        ("mirror", Trigger::Idle, true),
        ("spin_dance", Trigger::Manual, false),
        ("cute_dance", Trigger::Manual, false),
        ("run_left", Trigger::Manual, false),
        ("violin", Trigger::Manual, false),
        ("water_blaster", Trigger::Manual, false),
    ] {
        let index = catalog.index_by_id(id).unwrap();
        let action = &catalog.actions[index];
        assert_eq!(action.options.trigger, trigger, "{id}");
        assert_eq!(action.options.autonomous, autonomous, "{id}");
        assert!(action.playback == Playback::Once, "{id}");
        assert_eq!(action.source.canvas, [640, 640], "{id}");
        assert_eq!(action.source.foot, [320, 616], "{id}");
        assert_eq!(
            action.source.path,
            manifest.with_file_name(format!("{id}.webm")),
            "{id}"
        );
    }
}

#[test]
fn builtin_walk_segments_are_internal_hidden_once_resources() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let catalog = Catalog::load(&manifest).unwrap();
    for action in &catalog.actions {
        assert!(action.source.path.is_file(), "missing video: {}", action.id);
    }
    assert!(catalog.bindings.wander.is_none());
    let march = catalog.index_by_id("march").unwrap();
    assert_eq!(
        catalog.actions[march].source.path,
        manifest.with_file_name("march.webm")
    );
    assert!(catalog.actions[march].options.autonomous);

    for id in BUILTIN_WALK_IDS {
        let index = catalog.index_by_id(id).unwrap();
        let action = &catalog.actions[index];
        assert!(action.internal(), "{id}");
        assert!(action.hidden, "{id}");
        assert!(!action.imported, "{id}");
        assert!(!action.removed, "{id}");
        assert!(action.playback == Playback::Once, "{id}");
        assert_eq!(
            action.source.path,
            manifest.with_file_name(format!("{id}.webm")),
            "{id}"
        );
        assert_eq!(action.source.canvas, [640, 640], "{id}");
        assert_eq!(action.source.foot, [320, 616], "{id}");
        let anchor = action.anchor(640);
        assert_eq!((anchor.x, anchor.y), (320, 616), "{id}");
        assert_eq!(action.options.trigger, Trigger::Manual, "{id}");
        assert_eq!(action.options.category, Category::Daily, "{id}");
        assert!(action.options.no_mirror, "{id}");
        assert!(!action.options.autonomous, "{id}");
        assert_eq!(action.options.next, None, "{id}");
        assert!(action.enabled(), "{id}");
        assert!(!action.listed(), "{id}");
        assert!(!action.editable(), "{id}");
    }
    for action in &catalog.actions {
        assert_eq!(
            action.internal(),
            BUILTIN_WALK_IDS.contains(&action.id.as_str()),
            "{}",
            action.id
        );
        if action.internal() {
            assert!(!action.listed() && !action.editable() && !action.options.autonomous);
        }
    }
}

#[test]
fn internal_walk_segments_cannot_be_successors() {
    let temp = Temp::new("internal-successor");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let profile = temp.0.join("settings.json");
    let mut store = Store::open(profile, None).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();
    let wave = catalog.index_by_id("wave").unwrap();
    let mut options = catalog.actions[wave].options.clone();
    options.label = Some(catalog.actions[wave].label.clone());
    options.next = Some("walk_right_in".into());
    let error = catalog
        .update_builtin(wave, options, &mut store)
        .unwrap_err();
    let message = "内部行走片段不能作为后续动作：walk_right_in";
    assert!(error.to_string().contains(message), "{error}");

    let clip = write_clip(&temp, "custom.webm");
    catalog.add_imported(clip);
    let custom = catalog.index_by_id("imported:custom").unwrap();
    let draft = ActionOptions {
        label: Some("Custom".into()),
        next: Some("walk_left_out".into()),
        ..ActionOptions::default()
    };
    let error = catalog
        .save_drafts(vec![(custom, draft)], &mut store)
        .unwrap_err();
    let message = "内部行走片段不能作为后续动作：walk_left_out";
    assert!(error.to_string().contains(message), "{error}");
    assert_eq!(catalog.after(wave), catalog.idle);
    assert!(catalog.actions[custom].options.next.is_none());

    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let actions = manifest["actions"].as_array_mut().unwrap();
    let wave_index = actions
        .iter()
        .position(|action| action["id"] == "wave")
        .unwrap();
    actions[wave_index]["next"] = serde_json::json!("walk_right_in");
    let authored = serde_json::from_value(manifest).unwrap();
    assert_eq!(
        Catalog::resolve(authored, &temp.0).err().unwrap(),
        "内部行走片段不能作为后续动作：walk_right_in"
    );
}

#[test]
fn old_overrides_inherit_only_the_manifest_fields_they_did_not_write() {
    let temp = Temp::new("autonomy-merge");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["actions"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "a", "label": "A", "path": "a.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "category": "work",
            "autonomous": true, "cooldown_seconds": 1800, "scale": 112
        }),
        serde_json::json!({
            "id": "b", "label": "B", "path": "b.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "category": "work",
            "autonomous": true, "cooldown_seconds": 1800, "scale": 125
        }),
    ]);
    let mut catalog = Catalog::resolve(serde_json::from_value(manifest).unwrap(), &temp.0).unwrap();
    let settings = BTreeMap::from([
        (
            "a".to_owned(),
            serde_json::from_str::<ActionOptions>(r#"{"label":"旧名称","speed_percent":150}"#)
                .unwrap(),
        ),
        (
            "b".to_owned(),
            serde_json::from_str::<ActionOptions>(
                r#"{"category":"daily","autonomous":false,"scale":100}"#,
            )
            .unwrap(),
        ),
    ]);
    // Saving unrelated settings before loading the catalog must not pin 100%.
    let settings = serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
    catalog.load_builtin_options(&settings).unwrap();
    let a = catalog.index_by_id("a").unwrap();
    assert_eq!(catalog.actions[a].label, "旧名称");
    assert_eq!(catalog.actions[a].options.category, Category::Work);
    assert!(catalog.actions[a].options.autonomous);
    assert_eq!(catalog.actions[a].options.cooldown_seconds, 1800);
    assert_eq!(catalog.actions[a].options.speed_percent, 150);
    assert_eq!(catalog.actions[a].options.scale, 112);
    assert_eq!(catalog.actions[a].options.legacy_fields, [false; 3]);
    let b = catalog.index_by_id("b").unwrap();
    assert_eq!(catalog.actions[b].options.category, Category::Daily);
    assert!(!catalog.actions[b].options.autonomous);
    assert_eq!(catalog.actions[b].options.cooldown_seconds, 1800);
    assert_eq!(catalog.actions[b].options.scale, 100);
}

#[test]
fn cancelling_autonomy_on_a_manifest_action_survives_a_restart() {
    let temp = Temp::new("autonomy-cancel");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/motion/actions.json");
    let profile = temp.0.join("settings.json");
    let legacy: ActionOptions =
        serde_json::from_str(r#"{"label":"自定义伸懒腰","speed_percent":150}"#).unwrap();
    let mut catalog = Catalog::load(&manifest).unwrap();
    catalog
        .load_builtin_options(&BTreeMap::from([("stretch".to_owned(), legacy)]))
        .unwrap();
    let stretch = catalog.index_by_id("stretch").unwrap();
    assert!(catalog.actions[stretch].options.autonomous);
    assert_eq!(catalog.actions[stretch].options.category, Category::Mood);
    assert_eq!(catalog.actions[stretch].label, "自定义伸懒腰");

    let mut store = Store::open(profile.clone(), None).unwrap();
    let mut options = catalog.actions[stretch].options.clone();
    options.autonomous = false;
    catalog
        .update_builtin(stretch, options.clone(), &mut store)
        .unwrap();
    assert!(!store.settings.builtin_actions["stretch"].autonomous);

    let store = Store::open(profile, None).unwrap();
    let mut restarted = Catalog::load(&manifest).unwrap();
    restarted
        .load_builtin_options(&store.settings.builtin_actions)
        .unwrap();
    assert!(!restarted.actions[stretch].options.autonomous);
    assert_eq!(restarted.actions[stretch].options.category, Category::Mood);
    assert_eq!(restarted.actions[stretch].options.speed_percent, 150);
}

#[test]
fn manifest_rejects_an_out_of_range_cooldown() {
    let temp = Temp::new("invalid-cooldown");
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["actions"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "nap", "label": "Nap", "path": "nap.webm", "canvas": [100, 100],
            "foot": [50, 100], "playback": "once", "cooldown_seconds": 3601
        }));
    let manifest = serde_json::from_value(manifest).unwrap();
    assert_eq!(
        Catalog::resolve(manifest, &temp.0).err().unwrap(),
        "nap: 自主冷却必须在 0 到 3600 秒之间"
    );
}

fn manifest_with_bindings() -> serde_json::Value {
    let mut manifest = serde_json::from_str::<serde_json::Value>(MANIFEST).unwrap();
    manifest["bindings"] = serde_json::json!({
        "sleep": { "start": "start", "loop": "hold", "end": "end" },
        "wander": "wander",
        "drag": "drag",
        "drag_transition": { "start": "drag_in", "end": "drag_out" },
        "work_done": "done",
        "impact": "hit"
    });
    let actions = manifest["actions"].as_array_mut().unwrap();
    for (id, playback, hidden) in [
        ("start", "once", true),
        ("hold", "loop", true),
        ("end", "once", true),
        ("wander", "loop", true),
        ("drag", "loop", true),
        ("done", "once", false),
        ("hit", "once", false),
        ("drag_in", "once", true),
        ("drag_out", "once", true),
    ] {
        actions.push(serde_json::json!({
            "id": id, "label": id, "path": format!("{id}.webm"), "canvas": [100, 100],
            "foot": [50, 100], "playback": playback, "hidden": hidden
        }));
    }
    manifest
}

fn catalog(temp: &Temp) -> Catalog {
    Catalog::resolve(serde_json::from_str(MANIFEST).unwrap(), &temp.0).unwrap()
}

fn write_clip(temp: &Temp, name: &str) -> PathBuf {
    let path = temp.0.join(name);
    fs::write(&path, b"").unwrap();
    path
}
