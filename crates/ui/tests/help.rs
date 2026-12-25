//! Everything that can be clicked says what it does, in words that fit the help box.
use photic_core::engine::View;
use photic_core::params::*;
use photic_core::presets::FACTORY;
use photic_ui::app::Page;
use photic_ui::canvas::{small_w, text_w, H, W};
use photic_ui::{Action, App, Feed, Input};

fn feed(values: Values, user: &[photic_core::presets::Preset]) -> Feed<'_> {
    Feed {
        values,
        view: View::default(),
        events: vec![],
        levels: [0.0; 4],
        title: ("PRISM CHOIR".into(), "TONAL".into()),
        busy: false,
        can_undo: true,
        can_redo: false,
        user,
        calm: true,
        midi: 2,
        played: 0,
        zoom: 20,
        most_zoom: 30,
        bare: true,
        note: "SAVED SOMETHING".into(),
    }
}

#[test]
fn every_control_explains_itself() {
    let user = FACTORY[..2].to_vec();
    let user = &user;
    let mut cases = vec![(Page::Play, 0, 0), (Page::Grid, 0, 0), (Page::Presets, 0, 0), (Page::Mod, 0, 0), (Page::Mod, 0, 1), (Page::Mod, 0, 2)];
    cases.extend((0..=CHAIN.len()).map(|m| (Page::Fx, m, 0)));
    let sweep = |(page, module, tab): (Page, usize, usize)| {
        let mut silent = std::collections::BTreeSet::new();
        let mut app = App::new();
        (app.page, app.module) = (page, module);
        let at = |x: i32, y: i32, pressed: bool, released: bool| Input { x: x as f32, y: y as f32, pressed, down: pressed, released, dt: 0.016, ..Default::default() };
        if page == Page::Mod {
            app.frame(at(40 + tab as i32 * 72, 44, true, false), &feed(defaults(), user));
            app.frame(at(40 + tab as i32 * 72, 44, false, true), &feed(defaults(), user));
        }
        // The panel and the bars are the same on every page.
        let right = if page == Page::Fx && module > 0 { 386 } else { W };
        for y in (1..H).step_by(4) {
            for x in (1..right).step_by(5) {
                app.frame(at(x, y, false, false), &feed(defaults(), user));
                let (hint, more) = (&app.ui.hint, &app.ui.more);
                if app.ui.hot != 0 && hint.is_empty() {
                    silent.insert(format!("{page:?} {module} {tab}: {} {}", x / 20 * 20, y / 12 * 12));
                }
                for s in [hint, more] {
                    assert!(small_w(s) <= 168, "{s:?} does not fit");
                }
            }
        }
        silent
    };
    let mut silent = std::collections::BTreeSet::new();
    // A few at a time.
    for some in cases.chunks(6) {
        std::thread::scope(|t| {
            let jobs: Vec<_> = some.iter().map(|c| t.spawn(|| sweep(*c))).collect();
            jobs.into_iter().for_each(|j| silent.extend(j.join().unwrap()));
        });
    }
    assert!(silent.is_empty(), "no help at {silent:#?}");
}

#[test]
fn the_top_bar_wins_over_an_old_message() {
    let mut app = App::new();
    let at = |x: f32| Input { x, y: 14.0, dt: 0.016, ..Default::default() };
    let box_of = |a: &App| a.ui.c.px.chunks(4).enumerate().filter(|(i, _)| (296..320).contains(&(*i as i32 / W)) && *i as i32 % W > 392).map(|(_, p)| p[0]).collect::<Vec<_>>();
    app.frame(at(300.0), &feed(defaults(), &[]));
    let mut seen = vec![];
    // NEW, SAVE, undo, redo, view, move, close.
    for x in [432.0, 455.0, 478.0, 497.0, 516.0, 535.0, 558.0] {
        app.frame(at(x), &feed(defaults(), &[]));
        let now = box_of(&app);
        assert!(!seen.contains(&now), "the help box did not change at {x}");
        seen.push(now);
    }
}

#[test]
fn saving_and_deleting_ask_first() {
    let user = vec![{
        let mut p = FACTORY[0].clone();
        p.name = "OOPS".into();
        p
    }];
    let mut app = App::new();
    let run = |app: &mut App, i: Input| -> Vec<Action> { app.frame(Input { dt: 0.016, ..i }, &feed(defaults(), &user)) };
    let click = |app: &mut App, x: f32, y: f32| -> Vec<Action> {
        let i = |pressed, down, released| Input { x, y, pressed, down, released, ..Default::default() };
        let mut a = run(app, i(true, true, false));
        a.extend(run(app, i(false, false, true)));
        a.extend(run(app, i(false, false, false)));
        a
    };
    let saved = |a: &[Action]| a.iter().find_map(|a| if let Action::Save(n) = a { Some(n.clone()) } else { None });
    let deleted = |a: &[Action]| a.iter().find_map(|a| if let Action::Delete(n) = a { Some(n.clone()) } else { None });
    // A double click on SAVE must not save anything.
    for _ in 0..3 {
        assert!(click(&mut app, 455.0, 14.0).is_empty());
    }
    assert!(app.typing());
    // Typing replaces the suggestion.
    run(&mut app, Input { text: "hi".into(), ..Default::default() });
    assert_eq!(saved(&run(&mut app, Input { enter: true, ..Default::default() })).as_deref(), Some("HI"));
    assert!(!app.typing());
    click(&mut app, 455.0, 14.0);
    run(&mut app, Input { back: true, ..Default::default() });
    assert!(saved(&run(&mut app, Input { enter: true, ..Default::default() })).is_none(), "a preset needs a name");
    assert!(click(&mut app, 345.0, 180.0).is_empty(), "cancel");
    assert!(!app.typing());

    app.page = Page::Presets;
    click(&mut app, 40.0, 308.0);
    assert!(deleted(&click(&mut app, 360.0, 45.0)).is_none(), "asks first");
    assert!(app.typing());
    click(&mut app, 345.0, 180.0);
    assert!(!app.typing(), "keep it");
    click(&mut app, 360.0, 45.0);
    assert_eq!(deleted(&click(&mut app, 230.0, 180.0)).as_deref(), Some("OOPS"));
    // Factory presets offer no such thing: the same spot loads one.
    click(&mut app, 40.0, 45.0);
    assert!(matches!(click(&mut app, 360.0, 45.0)[..], [Action::Load { .. }]));
}

#[test]
fn the_view_menu_sets_the_size_and_calm_mode() {
    let mut app = App::new();
    let mut click = |x: f32, y: f32| -> Vec<Action> {
        let i = |pressed, down, released| Input { x, y, pressed, down, released, dt: 0.016, ..Default::default() };
        [i(true, true, false), i(false, false, true), i(false, false, false)].into_iter().flat_map(|i| app.frame(i, &feed(defaults(), &[]))).collect()
    };
    // Four sizes fit this screen; calm mode, which is on, comes after them.
    for (row, want) in [(0, "Zoom(15)"), (3, "Zoom(30)"), (4, "Calm(false)")] {
        click(516.0, 14.0);
        assert_eq!(format!("{:?}", click(516.0, 35.0 + row as f32 * 10.0)), format!("[{want}]"));
    }
}

#[test]
fn preset_names_fit() {
    for p in FACTORY.iter() {
        let n = p.name.to_uppercase();
        assert!(text_w(&n) <= 102 || small_w(&n) <= 102, "{n}");
    }
}
