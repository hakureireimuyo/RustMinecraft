use super::*;

fn frontend_with_no_io() -> Frontend {
    let mut frontend = Frontend::new();
    frontend.worlds.clear();
    frontend.form = CreateForm::default();
    frontend.form.name = "hills".into();
    frontend
}

#[test]
fn form_cycles_world_parameters_and_builds_a_binary_world_spec() {
    let mut frontend = frontend_with_no_io();
    frontend.focused = Some(InputField::Seed);
    frontend.on_text("42x");
    assert_eq!(
        frontend.form.seed, "42",
        "non-digits are ignored in seed input"
    );
    let first = frontend.form.clone();
    for kind in [
        ParamKind::Algorithm,
        ParamKind::Mode,
        ParamKind::Height,
        ParamKind::Biome,
        ParamKind::Size,
        ParamKind::Step,
    ] {
        let before = frontend.form.value_label(kind);
        frontend.form.cycle(kind, 1);
        assert_ne!(
            frontend.form.value_label(kind),
            before,
            "{kind:?} should change"
        );
    }
    assert_ne!(frontend.form.algorithm, first.algorithm);
    let spec = frontend.form.build_spec().unwrap();
    assert_eq!(spec.seed, Some(42));
    assert_eq!(spec.algorithm, Algorithm::GenerationLod);
    assert_eq!(spec.mode, WorldMode::Preview);
    assert!(spec.biome.is_some());
    assert!(spec.size.multiplier() > 1);
    assert!(spec.generation_step.step() > 1);
    assert_eq!(
        WorldSpec::from_bytes(&spec.to_bytes().unwrap()).unwrap(),
        spec
    );
}

#[test]
fn create_validates_name_and_seed_and_blocks_duplicate_save_names() {
    let mut frontend = frontend_with_no_io();
    frontend.tab = Tab::Create;
    frontend.form.name = "bad name".into();
    assert_eq!(frontend.on_key(KeyCode::Enter, false), FrontendAction::None);
    assert!(frontend.error.as_deref().unwrap().contains("NAME"));

    frontend.form.name = "hills".into();
    frontend.form.seed = "4294967296".into();
    assert_eq!(frontend.on_key(KeyCode::Enter, false), FrontendAction::None);
    assert!(frontend.error.as_deref().unwrap().contains("SEED"));

    frontend.form.seed = "4294967295".into();
    assert!(matches!(
        frontend.on_key(KeyCode::Enter, false),
        FrontendAction::Create { ref name, ref spec }
            if name == "hills" && spec.seed == Some(u32::MAX)
    ));
    frontend.worlds.push(LoadEntry {
        name: "hills".into(),
        spec: Some(WorldSpec::default()),
        error: None,
    });
    assert_eq!(frontend.on_key(KeyCode::Enter, false), FrontendAction::None);
    assert!(
        frontend
            .error
            .as_deref()
            .unwrap()
            .contains("ALREADY EXISTS")
    );
}

#[test]
fn menu_widgets_scale_and_hit_the_expected_actions() {
    let frontend = frontend_with_no_io();
    for screen in [(1280, 720), (800, 600), (1920, 1080)] {
        let canvas = Canvas::new(screen);
        let click_nav = (canvas.px(292.0) as f64, canvas.py(17.0) as f64);
        assert_eq!(
            frontend.hit(screen, click_nav),
            Some(Widget::Nav(Tab::Create))
        );
        let click_exit = (canvas.px(590.0) as f64, canvas.py(17.0) as f64);
        assert_eq!(frontend.hit(screen, click_exit), Some(Widget::Exit));
    }
    assert_eq!(frontend.hit((1280, 720), (-1.0, -1.0)), None);
}

#[test]
fn text_editing_is_limited_to_ascii_file_safe_names_and_digits() {
    let mut frontend = frontend_with_no_io();
    frontend.form.name.clear();
    frontend.focused = Some(InputField::Name);
    frontend.on_text("新Hills-01_!");
    assert_eq!(frontend.form.name, "Hills-01_");
    frontend.on_key(KeyCode::Backspace, false);
    assert_eq!(frontend.form.name, "Hills-01");
}

#[test]
fn archive_errors_are_rendered_with_an_ascii_reason() {
    let old_version = "worlds/old.world: 不支持的存档版本: 2（当前 3）；旧存档已不兼容";
    assert_eq!(
        display_error(old_version),
        "UNSUPPORTED SAVE VERSION - RECREATE WORLD"
    );
    assert_eq!(
        display_error("worlds/cut.world: 二进制数据被截断"),
        "TRUNCATED SAVE ARCHIVE"
    );
    assert_eq!(display_error("NAME ALREADY EXISTS"), "NAME ALREADY EXISTS");
}

#[test]
fn create_widget_clicks_focus_inputs_cycle_values_and_load_rows() {
    let screen = (1280, 720);
    let canvas = Canvas::new(screen);
    let click = |x: f32, y: f32| (canvas.px(x) as f64, canvas.py(y) as f64);
    let mut frontend = frontend_with_no_io();
    frontend.tab = Tab::Create;

    assert_eq!(
        frontend.on_click(screen, click(90.0, 95.0)),
        FrontendAction::None
    );
    assert_eq!(frontend.focused, Some(InputField::Name));
    frontend.form.name.clear();
    frontend.on_text("alpha_2");
    assert_eq!(frontend.form.name, "alpha_2");

    let algorithm = param_rects()
        .into_iter()
        .find_map(|(kind, rect)| (kind == ParamKind::Algorithm).then_some(rect))
        .unwrap();
    assert_eq!(
        frontend.on_click(
            screen,
            click(algorithm.x + algorithm.w * 0.75, algorithm.y + 11.0)
        ),
        FrontendAction::None
    );
    assert_eq!(frontend.form.algorithm, Algorithm::GenerationLod);
    assert_eq!(frontend.focused, None);
    frontend.form.cycle(ParamKind::Algorithm, 1);
    assert_eq!(
        frontend.form.build_spec().unwrap().algorithm,
        Algorithm::Superflat
    );
    frontend.form.cycle(ParamKind::Algorithm, 1);
    assert_eq!(frontend.form.algorithm, Algorithm::Natural);

    frontend.tab = Tab::Load;
    frontend.worlds = vec![LoadEntry {
        name: "alpha_2".into(),
        spec: Some(WorldSpec::default()),
        error: None,
    }];
    assert_eq!(
        frontend.on_click(screen, click(120.0, 100.0)),
        FrontendAction::Load("alpha_2".into())
    );
}
