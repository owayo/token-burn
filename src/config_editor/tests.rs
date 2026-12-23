use super::*;

fn field(section: Section, key: &str) -> Field {
    schema::fields(section)
        .into_iter()
        .find(|field| field.key == key)
        .unwrap()
}

fn page(section: Section, index: Option<usize>) -> Page {
    Page { section, index }
}

#[test]
fn new_config_is_only_created_on_save_and_loads_normally() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("nested/config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.validate().unwrap();
    assert!(!path.exists());
    assert!(draft.save().unwrap().is_none());
    let config = crate::config::Config::load(&path).unwrap();
    assert_eq!(config.settings.parallelism, 3);
    assert!(!draft.dirty());
}

#[test]
fn save_keeps_comments_unknown_keys_tildes_and_a_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    let original = std::fs::read_to_string(&path)
        .unwrap()
        .replace("parallelism = 3", "parallelism = 3 # keep this")
        .replace("[settings]", "[settings]\nfuture_option = 'keep-me'");
    std::fs::write(&path, &original).unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "parallelism"),
            Some("5"),
        )
        .unwrap();
    let backup = draft.save().unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(backup).unwrap(), original);
    let content = std::fs::read_to_string(path).unwrap();
    assert!(content.contains("parallelism = 5 # keep this"));
    assert!(content.contains("future_option = 'keep-me'"));
    assert!(content.contains("~/GitHub"));
}

#[test]
fn invalid_draft_and_external_updates_leave_original_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "dedup_scope"),
            Some("global"),
        )
        .unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "skip_within"),
            None,
        )
        .unwrap();
    assert!(draft.save().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    let mut draft = Draft::open(&path).unwrap();
    std::fs::write(&path, format!("{original}\n# external edit\n")).unwrap();
    assert!(draft.save().unwrap_err().to_string().contains("外部で変更"));
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("# external edit")
    );
}

#[test]
fn profile_rename_updates_references_and_referenced_profiles_cannot_be_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut draft = Draft::open(&tmp.path().join("config.toml")).unwrap();
    let index = draft.add(Section::Profiles, "").unwrap();
    let agent = page(Section::Agents, Some(0));
    let profile = page(Section::Profiles, Some(index));
    draft
        .set(
            agent,
            field(Section::Agents, "ai_usage.profiles"),
            Some("work"),
        )
        .unwrap();
    assert!(draft.remove(profile).is_err());
    draft
        .set(profile, field(Section::Profiles, "name"), Some("home"))
        .unwrap();
    assert_eq!(
        draft
            .input(agent, field(Section::Agents, "ai_usage.profiles"))
            .unwrap(),
        "home"
    );
    draft
        .set(agent, field(Section::Agents, "ai_usage.profiles"), None)
        .unwrap();
    draft.remove(profile).unwrap();
}

#[test]
fn edit_cancel_quit_and_save_are_separate_actions() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    let mut editor = Editor::new(Draft::open(&path).unwrap());
    editor
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    if let Some(Dialog::Edit { input, .. }) = &mut editor.dialog {
        input.text = "9".into();
        input.cursor = 1;
    } else {
        panic!("input must open");
    }
    editor
        .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(!editor.draft.dirty());
    editor
        .draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "parallelism"),
            Some("6"),
        )
        .unwrap();
    assert!(
        !editor
            .key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
            .unwrap()
    );
    assert!(matches!(editor.dialog, Some(Dialog::Quit)));
    editor
        .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    editor
        .key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE))
        .unwrap();
    assert!(matches!(editor.dialog, Some(Dialog::Save { .. })));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert!(
        editor
            .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap()
    );
    assert_eq!(
        crate::config::Config::load(&path)
            .unwrap()
            .settings
            .parallelism,
        6
    );
}

#[test]
fn unicode_input_and_line_arguments_round_trip() {
    let mut input = TextInput::new("a日本語".into());
    input.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    input.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    input.insert("本");
    assert_eq!(input.text, "a日本語");
    let tmp = tempfile::tempdir().unwrap();
    let mut draft = Draft::open(&tmp.path().join("config.toml")).unwrap();
    let agent = page(Section::Agents, Some(0));
    let command = field(Section::Agents, "command");
    let args = "claude\n--model\nmodel with spaces\n\"\"\n\"line1\\nline2\"";
    draft.set(agent, command, Some(args)).unwrap();
    assert_eq!(draft.input(agent, command).unwrap(), args);
}

#[test]
fn rendering_supports_normal_small_and_japanese_terminals() {
    use ratatui::{Terminal, backend::TestBackend};
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = Editor::new(Draft::open(&tmp.path().join("config.toml")).unwrap());
    for (width, height) in [(100, 30), (80, 24), (60, 18), (20, 5)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut nav = ratatui::widgets::ListState::default();
        let mut fields = ratatui::widgets::ListState::default();
        terminal
            .draw(|frame| ui::draw(frame, &editor, &mut nav, &mut fields))
            .unwrap();
        editor.prepare_save();
        terminal
            .draw(|frame| ui::draw(frame, &editor, &mut nav, &mut fields))
            .unwrap();
        editor.dialog = None;
    }
}

#[test]
fn a_small_settings_screen_shows_how_to_discard_unsaved_changes() {
    use ratatui::{Terminal, backend::TestBackend};
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = Editor::new(Draft::open(&tmp.path().join("config.toml")).unwrap());
    editor
        .key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    let mut terminal = Terminal::new(TestBackend::new(50, 10)).unwrap();
    terminal
        .draw(|frame| {
            ui::draw(
                frame,
                &editor,
                &mut Default::default(),
                &mut Default::default(),
            )
        })
        .unwrap();
    let text = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    let compact_text: String = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    assert!(compact_text.contains("破棄して終了"), "{text}");
    editor.compact = true;
    assert!(
        editor
            .key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE))
            .unwrap()
    );
    assert!(!editor.saved);
}

#[test]
fn a_small_settings_screen_blocks_saving_until_the_preview_is_visible() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut editor = Editor::new(Draft::open(&path).unwrap());
    editor.prepare_save();
    assert!(matches!(editor.dialog, Some(Dialog::Save { .. })));
    editor.compact = true;
    assert!(
        !editor
            .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap()
    );
    assert!(!editor.saved);
    assert!(!path.exists());
    assert!(matches!(editor.dialog, Some(Dialog::Save { .. })));
    editor.compact = false;
    assert!(
        editor
            .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap()
    );
    assert!(path.exists());
}

#[test]
fn nested_tables_stay_with_their_agents_after_edits_and_deletions() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.add(Section::Agents, "codex").unwrap();
    draft.add(Section::Profiles, "").unwrap();
    let first = page(Section::Agents, Some(0));
    let second = page(Section::Agents, Some(1));
    draft
        .set(
            first,
            field(Section::Agents, "env"),
            Some("ACCOUNT = \"first\""),
        )
        .unwrap();
    draft
        .set(
            second,
            field(Section::Agents, "env"),
            Some("ACCOUNT = \"second\""),
        )
        .unwrap();
    draft.save().unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            first,
            field(Section::Agents, "ai_usage.profiles"),
            Some("work"),
        )
        .unwrap();
    draft.save().unwrap();
    let config = crate::config::Config::load(&path).unwrap();
    assert_eq!(
        config.agents[0].ai_usage.as_ref().unwrap().profiles,
        ["work"]
    );
    assert!(config.agents[1].ai_usage.is_none());
    assert_eq!(config.agents[0].env["ACCOUNT"], "first");
    assert_eq!(config.agents[1].env["ACCOUNT"], "second");
    let mut draft = Draft::open(&path).unwrap();
    draft.remove(first).unwrap();
    draft.save().unwrap();
    let config = crate::config::Config::load(&path).unwrap();
    assert_eq!(config.agents.len(), 1);
    assert_eq!(config.agents[0].env["ACCOUNT"], "second");
    assert!(config.agents[0].ai_usage.is_none());
}

#[test]
fn env_changes_are_reviewable_without_leaking_values_or_command_credentials() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    let agent = page(Section::Agents, Some(0));
    draft
        .set(
            agent,
            field(Section::Agents, "env"),
            Some("API_TOKEN = \"old-secret\""),
        )
        .unwrap();
    draft.save().unwrap();
    draft
        .set(
            agent,
            field(Section::Agents, "env"),
            Some("API_TOKEN = \"new-secret\""),
        )
        .unwrap();
    draft
        .set(
            agent,
            field(Section::Agents, "command"),
            Some("claude\n--api-key\ncommand-secret"),
        )
        .unwrap();
    let changes = draft.changes().join("\n");
    assert!(changes.contains("API_TOKEN"));
    assert!(!changes.contains("old-secret"));
    assert!(!changes.contains("new-secret"));
    assert!(!changes.contains("command-secret"));
}

#[test]
fn undo_restores_deletion_and_optional_value_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = Editor::new(Draft::open(&tmp.path().join("config.toml")).unwrap());
    editor.field = 3;
    editor
        .key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        editor
            .draft
            .input(
                page(Section::Settings, None),
                field(Section::Settings, "skip_within")
            )
            .unwrap(),
        ""
    );
    editor
        .key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        editor
            .draft
            .input(
                page(Section::Settings, None),
                field(Section::Settings, "skip_within")
            )
            .unwrap(),
        "1d"
    );
}

#[test]
fn no_final_newline_and_default_value_confirmation_do_not_dirty_existing_config() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    let original = std::fs::read_to_string(&path)
        .unwrap()
        .trim_end()
        .to_string();
    std::fs::write(&path, &original).unwrap();
    let mut draft = Draft::open(&path).unwrap();
    assert!(!draft.dirty());
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "parallelism"),
            Some("3"),
        )
        .unwrap();
    assert!(!draft.dirty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn saving_through_a_symlink_keeps_link_permissions_and_private_backup() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("actual.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = tmp.path().join("config.toml");
    symlink(&path, &link).unwrap();
    let mut draft = Draft::open(&link).unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "parallelism"),
            Some("4"),
        )
        .unwrap();
    let backup = draft.save().unwrap().unwrap();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(
        std::fs::metadata(backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        crate::config::Config::load(&link)
            .unwrap()
            .settings
            .parallelism,
        4
    );
}

#[test]
fn crlf_line_endings_are_preserved_on_save() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.save().unwrap();
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace('\n', "\r\n");
    std::fs::write(&path, text).unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "parallelism"),
            Some("4"),
        )
        .unwrap();
    draft.save().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\r\n"));
    assert!(!text.replace("\r\n", "").contains('\n'));
    crate::config::Config::load(&path).unwrap();
}

#[test]
fn profiles_with_quotes_or_newlines_survive_the_picker() {
    let tmp = tempfile::tempdir().unwrap();
    let mut draft = Draft::open(&tmp.path().join("config.toml")).unwrap();
    draft.add(Section::Profiles, "").unwrap();
    let profile = page(Section::Profiles, Some(0));
    let name = "\"home\naccount";
    draft
        .set(profile, field(Section::Profiles, "name"), Some(name))
        .unwrap();
    draft
        .set(
            page(Section::Agents, Some(0)),
            field(Section::Agents, "ai_usage.profiles"),
            Some(&document::lines_text(&[name.into()])),
        )
        .unwrap();
    let mut editor = Editor::new(draft);
    editor.select_page(page(Section::Agents, Some(0)));
    editor.field = editor
        .fields()
        .iter()
        .position(|field| field.key == "ai_usage.profiles")
        .unwrap();
    editor
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    if let Some(Dialog::Choose { checked, .. }) = &editor.dialog {
        assert_eq!(checked.as_ref().unwrap(), &[name]);
    } else {
        panic!("profile picker must open");
    }
    editor
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    editor.draft.validate().unwrap();
}

#[test]
fn inline_agents_accept_nested_profile_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let mut draft = Draft::open(&tmp.path().join("config.toml")).unwrap();
    let agents = draft
        .doc
        .as_table_mut()
        .remove("agents")
        .unwrap()
        .into_value()
        .unwrap();
    draft.doc["agents"] = toml_edit::Item::Value(agents);
    draft.add(Section::Profiles, "").unwrap();
    draft
        .set(
            page(Section::Agents, Some(0)),
            field(Section::Agents, "ai_usage.profiles"),
            Some("work"),
        )
        .unwrap();
    draft.add(Section::Agents, "codex").unwrap();
    draft.save().unwrap();
    let config = crate::config::Config::load(&draft.path).unwrap();
    assert_eq!(
        config.agents[0].ai_usage.as_ref().unwrap().profiles,
        ["work"]
    );
    assert_eq!(config.agents[1].provider.as_deref(), Some("codex"));
}

#[test]
fn invalid_numeric_edit_shows_its_error_in_the_dialog() {
    use ratatui::{Terminal, backend::TestBackend};
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = Editor::new(Draft::open(&tmp.path().join("config.toml")).unwrap());
    editor
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    if let Some(Dialog::Edit { input, .. }) = &mut editor.dialog {
        input.text = "0".into();
        input.cursor = 1;
    }
    editor
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(matches!(editor.dialog, Some(Dialog::Edit { .. })));
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| {
            ui::draw(
                frame,
                &editor,
                &mut Default::default(),
                &mut Default::default(),
            )
        })
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .contains("入力を確認してください")
    );
}

#[test]
fn editing_a_value_keeps_the_comment_lines_above_its_key() {
    // 既存のキーへの `insert` はキー側の書式（上のコメント行）を作り直して消していた。
    // `token-burn init` の雛形では、値を 1 つ編集して保存しただけで説明のコメントが消えた。
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    crate::init::run_init(&path, false).unwrap();
    let original = std::fs::read_to_string(&path).unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "cleanup_after"),
            Some("14d"),
        )
        .unwrap();
    draft
        .set(
            page(Section::Agents, Some(0)),
            field(Section::Agents, "reset_weekday"),
            Some("tuesday"),
        )
        .unwrap();
    draft.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    let lost: Vec<_> = original
        .lines()
        .filter(|line| line.trim_start().starts_with('#') && !saved.contains(line))
        .collect();
    assert!(lost.is_empty(), "{lost:#?}");
    let config = crate::config::Config::load(&path).unwrap();
    assert_eq!(config.settings.cleanup_after.as_deref(), Some("14d"));
}

#[test]
fn renaming_a_profile_does_not_add_ai_usage_to_other_agents() {
    // `Item::get_mut` は無いキーを作るので、`ai_usage` を持たないエージェントに
    // `ai_usage = {}` が書き込まれていた（変更一覧には出ない）。
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    let mut draft = Draft::open(&path).unwrap();
    draft.add(Section::Profiles, "").unwrap();
    draft.save().unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            page(Section::Profiles, Some(0)),
            field(Section::Profiles, "name"),
            Some("home"),
        )
        .unwrap();
    draft.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("ai_usage = {"), "{saved}");
    assert_eq!(draft.profile_options()[0].0, "home");
}

#[test]
fn inline_tables_receive_inline_children_instead_of_panicking_or_dropping_them() {
    // 末尾カンマ付きのインラインのエージェント（TOML 1.1）にプロファイルを選ぶと、
    // 文書を文字列にする時点で toml_edit が panic していた。
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    std::fs::write(
        &path,
        r#"agents = [
  { name = "claude", provider = "claude", command = ["claude"], reset_weekday = "monday", reset_time = "09:00", timezone = "UTC", },
]
[settings]
parallelism = 1
[prompts]
default = "x"
[[targets]]
directory = "/tmp"
[ai_usage]
enabled = true
[[ai_usage.profiles]]
name = "work"
profile = "Work"
"#,
    )
    .unwrap();
    crate::config::Config::load(&path).unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft
        .set(
            page(Section::Agents, Some(0)),
            field(Section::Agents, "ai_usage.profiles"),
            Some("work"),
        )
        .unwrap();
    let rendered = draft.doc.to_string();
    let config = crate::config::Config::parse(&rendered, &path).unwrap();
    let profiles = config.agents[0].ai_usage.as_ref().unwrap();
    assert_eq!(profiles.profiles, ["work"]);

    // インラインの `ai_usage` に足したプロファイルが、保存した文書から消えない。
    std::fs::write(
        &path,
        r#"ai_usage = { enabled = false }
[settings]
parallelism = 1
[prompts]
default = "x"
[[agents]]
name = "claude"
command = ["claude"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"
[[targets]]
directory = "/tmp"
"#,
    )
    .unwrap();
    let mut draft = Draft::open(&path).unwrap();
    draft.add(Section::Profiles, "").unwrap();
    let rendered = draft.doc.to_string();
    let config = crate::config::Config::parse(&rendered, &path).unwrap();
    assert_eq!(config.ai_usage.unwrap().profiles.len(), 1, "{rendered}");
}

#[test]
fn alt_gr_characters_reach_the_input_field_on_windows() {
    // Windows では AltGr が Ctrl+Alt として届く。ドイツ語の配列の `@`（AltGr+Q）や `\` が
    // 入力できなかった。ほかの OS の Ctrl+Alt 付きの文字は従来どおり入れない。
    let mut input = input::TextInput::new(String::new());
    for ch in ['@', '\\', '{'] {
        input.key(KeyEvent::new(
            KeyCode::Char(ch),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ));
    }
    assert_eq!(input.text, if cfg!(windows) { "@\\{" } else { "" });
}

#[test]
fn a_broken_config_reports_its_position_without_quoting_values() {
    // 構文の誤りにファイル名も行・列も出ず、大きな設定のどこが壊れているか探せなかった。
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.toml");
    std::fs::write(
        &path,
        "[settings]\nparallelism = 3\napi_key = \"topsecret\n",
    )
    .unwrap();
    let error = format!("{:#}", Draft::open(&path).err().unwrap());
    assert!(error.contains("config.toml"), "{error}");
    assert!(error.contains("at line 3"), "{error}");
    assert!(!error.contains("topsecret"), "{error}");
}

#[test]
fn scrolling_the_save_preview_past_its_end_still_scrolls_back_at_once() {
    // ↓ を押した回数だけ位置が増え続け、末尾を過ぎた分だけ ↑ を押しても画面が動かなかった。
    use ratatui::{Terminal, backend::TestBackend};
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = Editor::new(Draft::open(&tmp.path().join("config.toml")).unwrap());
    editor.prepare_save();
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let mut draw = |editor: &Editor| {
        terminal
            .draw(|frame| {
                ui::draw(
                    frame,
                    editor,
                    &mut Default::default(),
                    &mut Default::default(),
                )
            })
            .unwrap();
    };
    draw(&editor);
    let offset = |editor: &Editor| match &editor.dialog {
        Some(Dialog::Save { offset, .. }) => offset.get(),
        _ => panic!("the save preview must stay open"),
    };
    for _ in 0..60 {
        editor
            .key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .unwrap();
        draw(&editor);
    }
    let end = offset(&editor);
    assert!(end < 60, "描画で使える位置へ詰める: {end}");
    editor
        .key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(offset(&editor), end.saturating_sub(1));
}

fn new_editor(dir: &tempfile::TempDir) -> Editor {
    Editor::new(Draft::open(&dir.path().join("config.toml")).unwrap())
}

fn press(editor: &mut Editor, code: KeyCode) -> bool {
    editor.key(KeyEvent::new(code, KeyModifiers::NONE)).unwrap()
}

fn type_keys(input: &mut TextInput, codes: &[KeyCode]) {
    for code in codes {
        input.key(KeyEvent::new(*code, KeyModifiers::NONE));
    }
}

/// `key` の項目へ移動する（詳細項目も選べるようにする）。
fn select_field(editor: &mut Editor, target: Page, key: &str) {
    editor.advanced = true;
    editor.select_page(target);
    editor.field = editor
        .fields()
        .iter()
        .position(|field| field.key == key)
        .unwrap();
}

#[test]
fn cursor_movement_stays_on_character_and_line_boundaries() {
    use KeyCode::{Backspace, Char, Delete, Down, End, Enter, Home, Left, Right, Up};
    let original = "ab\n日本語\nxyz";
    let mut input = TextInput::new(original.into());
    // 末尾では、右・下・Delete で何も起きない。
    type_keys(&mut input, &[Right, Down, Delete]);
    assert_eq!(input.position(), (2, 3));
    // 上下の移動は文字数で列を合わせ、短い行では行末に止まる（桁は全角を 2 と数える）。
    type_keys(&mut input, &[Up]);
    assert_eq!(input.position(), (1, 6));
    type_keys(&mut input, &[Up]);
    assert_eq!(input.position(), (0, 2));
    // 先頭では、左・上・Backspace で何も起きない。
    type_keys(&mut input, &[Home, Left, Up, Backspace]);
    assert_eq!(input.position(), (0, 0));
    assert_eq!(input.text, original);
    // 行末の次は次の行の先頭。Home と End は今いる行の中で動く。
    type_keys(&mut input, &[Right, Right, Right]);
    assert_eq!(input.position(), (1, 0));
    type_keys(&mut input, &[Right, End]);
    assert_eq!(input.position(), (1, 6));
    // Delete は 1 文字（UTF-8 の 3 バイト）を消し、行末では次の行とつなぐ。
    type_keys(&mut input, &[Home, Delete]);
    assert_eq!(input.text, "ab\n本語\nxyz");
    type_keys(&mut input, &[End, Delete]);
    assert_eq!(input.text, "ab\n本語xyz");
    // Ctrl-U は行頭までを消し、前の行には届かない。
    input.key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL));
    assert_eq!(input.text, "ab\nxyz");
    assert_eq!(input.position(), (1, 0));
    type_keys(&mut input, &[Enter, Char('é')]);
    assert_eq!(input.text, "ab\n\néxyz");
    assert_eq!(input.position(), (2, 1));
}

#[test]
fn navigation_stays_inside_the_lists_and_hiding_details_resets_the_field() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = new_editor(&tmp);
    press(&mut editor, KeyCode::Up);
    assert_eq!(editor.field, 0);
    for _ in 0..50 {
        press(&mut editor, KeyCode::Down);
    }
    assert_eq!(editor.field, editor.fields().len() - 1);
    // 左の一覧ではページを移り、項目の選択は先頭へ戻す。
    press(&mut editor, KeyCode::Esc);
    for _ in 0..50 {
        press(&mut editor, KeyCode::Down);
    }
    assert_eq!(editor.page, editor.pages().len() - 1);
    assert_eq!(editor.field, 0);
    // 一覧の Enter は、値を編集せずに項目の側へ移るだけ。
    assert!(!press(&mut editor, KeyCode::Enter));
    assert!(!editor.sidebar && editor.dialog.is_none());

    // 詳細項目を隠すと項目が減る。末尾を選んだままだと、範囲の外を指してしまう。
    editor.select_page(page(Section::Agents, Some(0)));
    let basic = editor.fields().len();
    press(&mut editor, KeyCode::Char('x'));
    assert!(editor.fields().len() > basic);
    for _ in 0..50 {
        press(&mut editor, KeyCode::Down);
    }
    press(&mut editor, KeyCode::Char('x'));
    assert_eq!((editor.field, editor.fields().len()), (0, basic));
}

#[test]
fn agents_are_added_deleted_and_restored_from_the_keyboard() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = new_editor(&tmp);
    // 追加できないページでは、どこで追加できるかを案内する。
    press(&mut editor, KeyCode::Char('a'));
    assert!(editor.dialog.is_none());
    assert!(editor.notice.contains("追加できます"), "{}", editor.notice);

    let before = editor.draft.count(Section::Agents);
    editor.select_page(page(Section::Agents, None));
    press(&mut editor, KeyCode::Enter);
    for _ in 0..5 {
        press(&mut editor, KeyCode::Down);
    }
    assert!(matches!(editor.dialog, Some(Dialog::AddAgent(2))));
    press(&mut editor, KeyCode::Up);
    press(&mut editor, KeyCode::Enter);
    let added = page(Section::Agents, Some(before));
    assert_eq!(editor.current(), added);
    assert_eq!(
        editor
            .draft
            .input(added, field(Section::Agents, "provider"))
            .unwrap(),
        "codex"
    );

    // y 以外のキーでは消さない。
    press(&mut editor, KeyCode::Char('d'));
    press(&mut editor, KeyCode::Char('n'));
    assert!(matches!(editor.dialog, Some(Dialog::Delete)));
    press(&mut editor, KeyCode::Esc);
    assert_eq!(editor.draft.count(Section::Agents), before + 1);
    press(&mut editor, KeyCode::Char('d'));
    press(&mut editor, KeyCode::Char('y'));
    assert_eq!(editor.draft.count(Section::Agents), before);
    assert_eq!(editor.current(), page(Section::Agents, None));
    press(&mut editor, KeyCode::Char('u'));
    assert_eq!(editor.draft.count(Section::Agents), before + 1);
}

#[test]
fn choices_offer_unset_and_keep_values_this_version_does_not_know() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = new_editor(&tmp);
    let agent = page(Section::Agents, Some(0));
    let weekday = field(Section::Agents, "reset_weekday");
    select_field(&mut editor, agent, "reset_weekday");
    // 任意の項目は、選択肢の先頭の「未設定」で指定を外せる。
    press(&mut editor, KeyCode::Enter);
    for _ in 0..20 {
        press(&mut editor, KeyCode::Up);
    }
    press(&mut editor, KeyCode::Enter);
    assert_eq!(editor.draft.input(agent, weekday).unwrap(), "");
    press(&mut editor, KeyCode::Enter);
    for _ in 0..20 {
        press(&mut editor, KeyCode::Down);
    }
    press(&mut editor, KeyCode::Enter);
    assert_eq!(editor.draft.input(agent, weekday).unwrap(), "sunday");

    // この版が知らない値は「現在の値」として選ばれた状態で開き、Enter だけでは変わらない。
    let settings = page(Section::Settings, None);
    editor.draft.doc["settings"]["dedup_scope"] = toml_edit::value("team");
    select_field(&mut editor, settings, "dedup_scope");
    press(&mut editor, KeyCode::Enter);
    let Some(Dialog::Choose {
        options, selected, ..
    }) = &editor.dialog
    else {
        panic!("the choice list must open");
    };
    assert_eq!(options[*selected].0, "team");
    press(&mut editor, KeyCode::Enter);
    assert_eq!(
        editor
            .draft
            .input(settings, field(Section::Settings, "dedup_scope"))
            .unwrap(),
        "team"
    );
}

#[test]
fn profiles_are_checked_with_space_and_undefined_ones_can_be_cleared() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = new_editor(&tmp);
    let agent = page(Section::Agents, Some(0));
    let profiles = field(Section::Agents, "ai_usage.profiles");
    // 登録が無ければ、選択肢を開かずに先に登録するよう案内する。
    select_field(&mut editor, agent, "ai_usage.profiles");
    press(&mut editor, KeyCode::Enter);
    assert!(editor.dialog.is_none());
    assert!(editor.notice.contains("登録"), "{}", editor.notice);

    editor.draft.add(Section::Profiles, "").unwrap();
    editor.draft.set(agent, profiles, Some("removed")).unwrap();
    select_field(&mut editor, agent, "ai_usage.profiles");
    press(&mut editor, KeyCode::Enter);
    // 先頭の登録済み（work）を選び、末尾に出る未定義（removed）を外す。
    press(&mut editor, KeyCode::Char(' '));
    press(&mut editor, KeyCode::Down);
    press(&mut editor, KeyCode::Char(' '));
    press(&mut editor, KeyCode::Enter);
    assert_eq!(editor.draft.input(agent, profiles).unwrap(), "work");
}

#[test]
fn switches_toggle_in_place_and_only_optional_values_can_be_cleared() {
    let tmp = tempfile::tempdir().unwrap();
    let mut editor = new_editor(&tmp);
    let settings = page(Section::Settings, None);
    let value = |editor: &Editor, key: &str| {
        editor
            .draft
            .input(settings, field(Section::Settings, key))
            .unwrap()
    };
    select_field(&mut editor, settings, "resume_interrupted");
    for expected in ["false", "true"] {
        press(&mut editor, KeyCode::Char(' '));
        assert!(editor.dialog.is_none());
        assert_eq!(value(&editor, "resume_interrupted"), expected);
    }
    select_field(&mut editor, settings, "skip_within");
    press(&mut editor, KeyCode::Backspace);
    assert_eq!(value(&editor, "skip_within"), "");
    select_field(&mut editor, settings, "limit");
    press(&mut editor, KeyCode::Delete);
    assert_eq!(value(&editor, "limit"), "10");
    assert!(
        editor.notice.contains("削除できません"),
        "{}",
        editor.notice
    );
}

#[test]
fn quitting_with_changes_asks_first_even_from_an_open_input() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("config.toml"),
        Draft::open(&tmp.path().join("new.toml"))
            .unwrap()
            .doc
            .to_string(),
    )
    .unwrap();
    // 変更が無ければ確認せずに終わる。
    assert!(press(&mut new_editor(&tmp), KeyCode::Char('q')));

    let mut editor = new_editor(&tmp);
    let settings = page(Section::Settings, None);
    editor
        .draft
        .set(settings, field(Section::Settings, "limit"), Some("7"))
        .unwrap();
    press(&mut editor, KeyCode::Enter);
    assert!(matches!(editor.dialog, Some(Dialog::Edit { .. })));
    let interrupt = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(!editor.key(interrupt).unwrap());
    assert!(matches!(editor.dialog, Some(Dialog::Quit)));
    // s は保存の確認へ進むだけで、まだ書き込まない。
    assert!(!press(&mut editor, KeyCode::Char('s')));
    assert!(matches!(editor.dialog, Some(Dialog::Save { .. })));
    assert!(!editor.saved);

    // 検証を通らない変更では保存の確認を開かず、理由を出す。
    press(&mut editor, KeyCode::Esc);
    for (key, text) in [("dedup_scope", Some("global")), ("skip_within", None)] {
        editor
            .draft
            .set(settings, field(Section::Settings, key), text)
            .unwrap();
    }
    press(&mut editor, KeyCode::Char('s'));
    assert!(editor.dialog.is_none());
    assert!(
        editor.notice.contains("保存できません"),
        "{}",
        editor.notice
    );
    // 破棄を選べば、保存せずに終わる。
    assert!(!press(&mut editor, KeyCode::Char('q')));
    assert!(press(&mut editor, KeyCode::Char('d')));
    assert!(!editor.saved);
}

/// `agents` に書く内容だけを差し替えられる、読み込みの検証を通る設定。
fn config_with_agent(agent: &str) -> String {
    format!(
        r#"[settings]
parallelism = 1

[prompts]
default = "x"

[[agents]]
name = "first"
{agent}
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"

[[targets]]
directory = "/tmp"
"#
    )
}

fn open_text(dir: &tempfile::TempDir, text: &str) -> Draft {
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).unwrap();
    Draft::open(&path).unwrap()
}

/// `token-burn init` の雛形と、それを開いた編集中の設定。
fn open_starter(dir: &tempfile::TempDir) -> (String, Draft) {
    let path = dir.path().join("config.toml");
    crate::init::run_init(&path, true).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    (text, Draft::open(&path).unwrap())
}

fn parse(draft: &Draft) -> crate::config::Config {
    crate::config::Config::parse(&draft.doc.to_string(), &draft.path).unwrap()
}

fn comment_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.trim_start().starts_with('#'))
        .collect()
}

#[test]
fn repeated_edits_of_a_crlf_config_do_not_accumulate_carriage_returns() {
    // 複数行文字列の中の改行も CRLF で保存する。欄へ戻した値に `\r` が残っていたので、編集して
    // 保存するたびに `\r` が 1 つずつ増えていた。
    let tmp = tempfile::tempdir().unwrap();
    let text = config_with_agent("command = [\"my-agent\"]\nenv = { NOTE = \"a\\nb\" }")
        .replace("\"x\"", "\"\"\"\nline1\nline2\"\"\"")
        .replace('\n', "\r\n");
    drop(open_text(&tmp, &text));
    let path = tmp.path().join("config.toml");
    let agent = page(Section::Agents, Some(0));
    let prompts = page(Section::Prompts, None);
    let prompt = field(Section::Prompts, "default");
    for round in 1..=3 {
        let mut draft = Draft::open(&path).unwrap();
        let shown = draft.input(prompts, prompt).unwrap();
        assert!(!shown.contains('\r'), "{shown:?}");
        draft
            .set(prompts, prompt, Some(&format!("{shown}!")))
            .unwrap();
        for (key, text) in [
            (
                "command",
                format!("my-agent\n\"line1\\nline2 {round}\"\nlast"),
            ),
            ("env", format!("NOTE = \"a\\nb {round}\"")),
        ] {
            draft
                .set(agent, field(Section::Agents, key), Some(&text))
                .unwrap();
        }
        draft.save().unwrap();
        let config = crate::config::Config::load(&path).unwrap();
        // 1 回目の編集から、入力した値がそのまま読み戻せる。
        assert_eq!(
            config.agents[0].command[1..],
            [format!("line1\nline2 {round}"), "last".into()]
        );
        assert_eq!(config.agents[0].env["NOTE"], format!("a\nb {round}"));
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("\r\r"), "{saved:?}");
        assert!(!saved.replace("\r\n", "").contains('\n'), "{saved:?}");
    }
}

#[test]
fn clearing_a_value_or_deleting_an_agent_keeps_the_comments_above_it() {
    // コメントは次の行の前置きとして持たれているので、行ごと消すと上の説明まで消えていた。
    let tmp = tempfile::tempdir().unwrap();
    let (original, mut draft) = open_starter(&tmp);
    draft
        .set(
            page(Section::Settings, None),
            field(Section::Settings, "cleanup_after"),
            None,
        )
        .unwrap();
    let text = draft.doc.to_string();
    assert_eq!(comment_lines(&text), comment_lines(&original));
    let above = text.lines().position(|line| line.contains("# report_dir"));
    let below = text.lines().position(|line| line.starts_with("limit = "));
    assert_eq!(above.unwrap() + 1, below.unwrap(), "{text}");

    // 消えるのは、エージェントの定義の中に書かれた説明だけ。
    draft.remove(page(Section::Agents, Some(0))).unwrap();
    let text = draft.doc.to_string();
    let lost: Vec<_> = comment_lines(&original)
        .into_iter()
        .filter(|line| !text.contains(line))
        .collect();
    assert_eq!(lost.len(), 2, "{lost:#?}");
    assert!(lost[0].starts_with("# token-burn が -p"), "{lost:#?}");
    assert!(!text.contains("\n\n\n"), "{text}");
    assert_eq!(parse(&draft).agents[0].name, "codex");
}

#[test]
fn deleting_the_last_entry_keeps_its_comments_at_the_end_of_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let text = config_with_agent("command = [\"my-agent\"]").replace(
        "\n[[targets]]\n",
        "\n[[scan]]\nbase_dirs = [\"/tmp\"]\n\n# 個別の対象\n\n[[targets]]\n# 絶対パス\n",
    );
    let mut draft = open_text(&tmp, &text);
    draft.remove(page(Section::Targets, Some(0))).unwrap();
    assert!(
        draft
            .doc
            .to_string()
            .ends_with("base_dirs = [\"/tmp\"]\n\n# 個別の対象\n"),
        "{}",
        draft.doc
    );
}

#[test]
fn an_added_agent_goes_after_the_comments_of_the_previous_one() {
    // 直前のエージェントの下に書いた説明より前に入り、説明が新しいエージェントの下へ移っていた。
    let tmp = tempfile::tempdir().unwrap();
    let (original, mut draft) = open_starter(&tmp);
    let index = draft.add(Section::Agents, "custom").unwrap();
    let text = draft.doc.to_string();
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {text}"))
    };
    assert!(at("# prompt = \"prompts/codex.md\"") < at("name = \"custom\""));
    assert!(at("name = \"custom\"") < at("# ---- ディレクトリ自動スキャン設定"));
    assert_eq!(comment_lines(&text), comment_lines(&original));
    draft.remove(page(Section::Agents, Some(index))).unwrap();
    assert_eq!(draft.doc.to_string(), original);

    // 次の見出しのすぐ上に書いた説明は、次の見出しのもの。空行が無くても引き離さない。
    let text = config_with_agent("command = [\"my-agent\"]")
        .replace("\n[[targets]]", "# 個別の対象\n[[targets]]");
    let mut draft = open_text(&tmp, &text);
    draft.add(Section::Agents, "custom").unwrap();
    let text = draft.doc.to_string();
    assert!(text.contains("# 個別の対象\n[[targets]]"), "{text}");
}

#[test]
fn an_added_agent_stays_put_when_an_earlier_one_is_deleted() {
    // 子の表は、親から離れた場所にも書ける。足した表は 1 つ前の表に続けて書き出されるので、前の
    // エージェントを消すと、そのコメントごと `[[targets]]` の前へ動いていた。
    let tmp = tempfile::tempdir().unwrap();
    let text = config_with_agent("command = [\"my-agent\"]");
    let text = format!("{text}\n# 起動時の環境変数\n[agents.env]\nACCOUNT = \"home\"\n");
    let mut draft = open_text(&tmp, &text);
    draft.add(Section::Agents, "custom").unwrap();
    draft.remove(page(Section::Agents, Some(0))).unwrap();
    let text = draft.doc.to_string();
    let below = "[[targets]]\ndirectory = \"/tmp\"\n\n# 起動時の環境変数\n\n[[agents]]\n";
    assert!(text.contains(below), "{text}");
    assert_eq!(parse(&draft).agents[0].name, "custom");
}

#[test]
fn clearing_and_restoring_entries_settles_on_one_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let (original, mut draft) = open_starter(&tmp);
    let settings = page(Section::Settings, None);
    let agent = page(Section::Agents, Some(0));
    draft.add(Section::Profiles, "").unwrap();
    let mut layouts = Vec::new();
    for _ in 0..3 {
        for (target, key, text) in [
            (settings, "cleanup_after", "7d"),
            (settings, "skip_within", "1d"),
            (agent, "ai_usage.profiles", "work"),
            (agent, "env", "ACCOUNT = \"home\""),
            (agent, "prompt", "x"),
        ] {
            let field = field(target.section, key);
            draft.set(target, field, None).unwrap();
            draft.set(target, field, Some(text)).unwrap();
        }
        for section in [Section::Scan, Section::Targets, Section::Agents] {
            let index = draft.add(section, "custom").unwrap();
            draft.remove(page(section, Some(index))).unwrap();
        }
        let text = draft.doc.to_string();
        assert!(!text.contains("\n\n\n"), "{text}");
        for line in comment_lines(&original) {
            assert!(text.contains(line), "{line}: {text}");
        }
        parse(&draft);
        layouts.push(text);
    }
    assert_eq!(layouts[0], layouts[1]);
    assert_eq!(layouts[1], layouts[2]);
}

#[test]
fn editing_one_variable_or_argument_keeps_the_others_as_written() {
    // 表と複数行の配列を 1 行に書き直していたので、1 つ変えただけでコメントと並びが消えていた。
    let tmp = tempfile::tempdir().unwrap();
    let text = config_with_agent(
        r#"command = [
  "my-agent",       # 本体
  # モデルの指定
  "--model", "opus",
  'say "hi"',       # 引用符はこのまま
  "--verbose",      # 消す引数
  "--last"
]"#,
    )
    .replace(
        "\n[[targets]]",
        r#"
[agents.env]
# 接続先
ZONE = "a"        # 変える
ACCOUNT = 'home'  # 変えない
# 名前の変わる変数
OLD = "1"

[[targets]]"#,
    );
    let mut draft = open_text(&tmp, &text);
    let agent = page(Section::Agents, Some(0));
    draft
        .set(
            agent,
            field(Section::Agents, "command"),
            Some("my-agent\n--model\nsonnet\nsay \"hi\"\n--last\n--json"),
        )
        .unwrap();
    draft
        .set(
            agent,
            field(Section::Agents, "env"),
            Some("ACCOUNT = \"home\"\nNEW = \"2\"\nZONE = \"b\""),
        )
        .unwrap();
    let expected = text
        .replace("\"opus\"", "\"sonnet\"")
        .replace("  \"--verbose\",      # 消す引数\n", "")
        .replace("  \"--last\"\n", "  \"--last\",\n  \"--json\"\n")
        .replace("ZONE = \"a\"", "ZONE = \"b\"")
        .replace("OLD = \"1\"", "NEW = \"2\"");
    assert_eq!(draft.doc.to_string(), expected);
    let config = parse(&draft);
    assert_eq!(config.agents[0].command.len(), 6);
    assert_eq!(config.agents[0].env["NEW"], "2");
}

#[test]
fn lists_and_variables_keep_their_shape_when_entries_come_and_go() {
    let tmp = tempfile::tempdir().unwrap();
    let scan = page(Section::Scan, Some(0));
    let exclude = field(Section::Scan, "exclude");
    for (before, items, after) in [
        // 1 行の配列。
        ("[]", "a", "[\"a\"]"),
        ("[\"a\"]", "a\nb", "[\"a\", \"b\"]"),
        ("[ \"a\", \"b\" ]", "b", "[ \"b\" ]"),
        ("[\"b\"]", "a\nb", "[\"a\", \"b\"]"),
        // 複数行の配列。行末のコメントは、書いた行の要素に付いたまま残る。
        (
            "[\n  \"a\",  # 1\n  \"b\",  # 2\n]",
            "a\nnew\nb",
            "[\n  \"a\",  # 1\n  \"new\",\n  \"b\",  # 2\n]",
        ),
        (
            "[\n  \"a\",  # 1\n  # 説明\n  \"b\",  # 2\n  \"c\",  # 3\n]",
            "a\nc",
            "[\n  \"a\",  # 1\n  # 説明\n  \"c\",  # 3\n]",
        ),
        // 最後の要素の後ろに、カンマが無い形。
        (
            "[\n  \"a\",  # 1\n  \"b\"   # 2\n]",
            "a\nb\nc",
            "[\n  \"a\",  # 1\n  \"b\",   # 2\n  \"c\"\n]",
        ),
        // 要素が無く、説明だけが書かれている。
        (
            "[   # 一覧\n  # 説明\n]",
            "a",
            "[   # 一覧\n  # 説明\n  \"a\"\n]",
        ),
    ] {
        let mut draft = open_text(&tmp, &format!("[[scan]]\nexclude = {before}\n"));
        draft.set(scan, exclude, Some(items)).unwrap();
        assert_eq!(
            draft.doc.to_string(),
            format!("[[scan]]\nexclude = {after}\n"),
            "{before} + {items:?}"
        );
    }

    let agent = page(Section::Agents, Some(0));
    let env = field(Section::Agents, "env");
    for (before, variables, after) in [
        ("{}", "A = \"1\"", "{ A = \"1\" }"),
        (
            "{ A = \"1\" }",
            "A = \"1\"\nB = \"2\"",
            "{ A = \"1\", B = \"2\" }",
        ),
        (
            "{A='1',B='2',C='3'}",
            "A = \"1\"\nC = \"3\"",
            "{A='1',C='3'}",
        ),
    ] {
        let mut draft = open_text(&tmp, &format!("[[agents]]\nenv = {before}  # 環境\n"));
        draft.set(agent, env, Some(variables)).unwrap();
        assert_eq!(
            draft.doc.to_string(),
            format!("[[agents]]\nenv = {after}  # 環境\n"),
            "{before} + {variables:?}"
        );
    }
}

#[test]
fn applying_a_list_with_numbers_unedited_leaves_the_file_alone() {
    // 文字列でない要素を欄に出していなかったので、開いて適用しただけで要素が消えていた。
    let tmp = tempfile::tempdir().unwrap();
    let agent = page(Section::Agents, Some(0));
    drop(open_text(
        &tmp,
        &config_with_agent(
            "command = [\"my-agent\", \"--port\", 8080]\nenv = { PORT = 8080, A = \"1\" }",
        ),
    ));
    let mut editor = new_editor(&tmp);
    let before = editor.draft.doc.to_string();
    let apply = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    for (key, shown) in [
        ("command", "my-agent\n--port\n8080"),
        ("env", "PORT = 8080\nA = \"1\""),
    ] {
        select_field(&mut editor, agent, key);
        press(&mut editor, KeyCode::Enter);
        let Some(Dialog::Edit { input, .. }) = &editor.dialog else {
            panic!("the input must open");
        };
        assert_eq!(input.text, shown);
        editor.key(apply).unwrap();
        assert!(editor.dialog.is_none(), "{}", editor.notice);
        assert_eq!(editor.draft.doc.to_string(), before);
    }
    let command = field(Section::Agents, "command");
    assert_eq!(editor.draft.display(agent, command), "my-agent --port 8080");

    // ほかの要素を変えたときも残り、入力した文字列として書くので、設定を読めるようになる。
    let mut draft = editor.draft;
    draft
        .set(agent, command, Some("my-agent\n--port\n8080\n--json"))
        .unwrap();
    let changes = draft.changes().join("\n");
    assert!(changes.contains("--port 8080 → "), "{changes}");
    draft
        .set(
            agent,
            field(Section::Agents, "env"),
            Some("PORT = \"8080\"\nA = \"1\""),
        )
        .unwrap();
    let config = parse(&draft);
    assert_eq!(
        config.agents[0].command,
        ["my-agent", "--port", "8080", "--json"]
    );
    assert_eq!(config.agents[0].env["PORT"], "8080");
}

/// 値の入力欄を開いた画面を描き、カーソルの位置と、カーソルのある行の各桁の文字を返す。
fn draw_input(editor: &Editor, width: u16) -> (usize, Vec<String>) {
    use ratatui::{Terminal, backend::TestBackend};
    let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
    terminal
        .draw(|frame| {
            ui::draw(
                frame,
                editor,
                &mut Default::default(),
                &mut Default::default(),
            )
        })
        .unwrap();
    let cursor = terminal.get_cursor_position().unwrap();
    let buffer = terminal.backend().buffer();
    let row = (0..width)
        .map(|x| buffer[(x, cursor.y)].symbol().to_string())
        .collect();
    (cursor.x.into(), row)
}

fn open_input(dir: &tempfile::TempDir, text: &str) -> Editor {
    let mut editor = new_editor(dir);
    select_field(&mut editor, page(Section::Settings, None), "report_dir");
    press(&mut editor, KeyCode::Enter);
    let Some(Dialog::Edit { input, .. }) = &mut editor.dialog else {
        panic!("the input must open");
    };
    *input = TextInput::new(text.into());
    editor
}

#[test]
fn the_cursor_stays_next_to_wide_text_that_scrolls_sideways() {
    // 横スクロールが全角の途中に当たると、文字は丸ごと描かれるのにカーソルだけが 1 桁左へ出ていた。
    // 欄の幅が偶数か奇数かで当たり方が変わる。
    let tmp = tempfile::tempdir().unwrap();
    for width in [60, 79, 80, 81, 100, 101, 120] {
        for text in [
            format!("{}終", "あ".repeat(80)),
            format!("a{}終", "あ".repeat(80)),
        ] {
            let mut editor = open_input(&tmp, &text);
            let (cursor, row) = draw_input(&editor, width);
            assert_eq!(row[cursor - 2], "終", "{width}: {cursor} {row:?}");
            press(&mut editor, KeyCode::Left);
            let (cursor, row) = draw_input(&editor, width);
            assert_eq!(row[cursor - 2], "あ", "{width}: {cursor} {row:?}");
        }
    }
}

#[test]
fn tabs_in_a_value_take_one_cell_on_screen() {
    // タブを描かずに桁だけ数えていたので、前後の文字がつながって見え、カーソルが右へずれていた。
    let tmp = tempfile::tempdir().unwrap();
    // 既存の値にはエスケープも入り得る。画面に出さない文字は、桁にも数えない。
    let (cursor, row) = draw_input(&open_input(&tmp, "a\tb\u{1b}\tc"), 80);
    assert_eq!(row[cursor - 5..cursor].concat(), "a b c");
    assert_eq!(row[cursor], " ");
}

#[test]
fn required_values_without_a_default_are_shown_as_missing() {
    // 並列ワーカー数が無い設定で「3」と出していたので、設定済みに見え、保存できない理由が
    // 分からなかった。
    let tmp = tempfile::tempdir().unwrap();
    let draft = open_text(
        &tmp,
        "[settings]\n[prompts]\n[[agents]]\n[[scan]]\n[[targets]]\n[ai_usage]\n[[ai_usage.profiles]]\n",
    );
    for (section, index, keys) in [
        (Section::Settings, None, &["parallelism"][..]),
        (Section::Prompts, None, &["default"]),
        (Section::Agents, Some(0), &["name", "command"]),
        (Section::Scan, Some(0), &["base_dirs"]),
        (Section::Targets, Some(0), &["directory"]),
        (Section::Profiles, Some(0), &["name", "profile"]),
    ] {
        for key in keys {
            assert_eq!(
                draft.display(page(section, index), field(section, key)),
                "未設定（必須）",
                "{key}"
            );
        }
    }
    // 読み込み側に既定値がある項目は、その値を出す。
    for (section, key, shown) in [
        (Section::Settings, "limit", "10"),
        (Section::Settings, "rate_limit_threshold", "95"),
        (Section::Settings, "resume_interrupted", "オン"),
        (Section::Usage, "command", "ai-usage --json"),
        (Section::Usage, "window", "weekly"),
    ] {
        assert_eq!(
            draft.display(page(section, None), field(section, key)),
            shown,
            "{key}"
        );
    }
}

#[test]
fn the_variable_count_is_not_affected_by_newlines_in_values() {
    let tmp = tempfile::tempdir().unwrap();
    let env = field(Section::Agents, "env");
    let agent = page(Section::Agents, Some(0));
    for (text, count) in [
        ("env = { A = \"x\\ny\\nz\" }", 1),
        ("env = { A = \"x\", B = \"\" }", 2),
        ("env = {}", 0),
    ] {
        let draft = open_text(&tmp, &config_with_agent(text));
        assert_eq!(
            draft.display(agent, env),
            format!("{count} 個の変数（Enter で編集）"),
            "{text}"
        );
    }
}
