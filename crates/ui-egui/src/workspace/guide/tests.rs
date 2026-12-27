#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::App as _;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use serde_json::{Value, json};

use super::card::Guide;
use super::player::{Canvas, Player};
use super::stage::{Audience, Halt, SEEN, Stage};
use super::topics::{TOPICS, Topic};
use crate::app::{Options, ShapeCraftApp};
use crate::menubar::AppAction;
use crate::settings::Settings;
use crate::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};
use crate::workspace::toolbar::ToolKind;

fn kernel() -> Arc<dyn shapecraft_kernel::Kernel> {
    Arc::new(shapecraft_kernel_occt::OcctKernel::new())
}

fn topic(id: &str) -> &'static Topic {
    TOPICS.iter().find(|t| t.id == id).unwrap()
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    crate::theme::apply_style(&ctx);
    ctx
}

/// Watches a play without a picture: which steps it says it does.
#[derive(Default)]
struct Reader {
    steps: BTreeSet<usize>,
}

impl Audience for Reader {
    fn scale(&self) -> f32 {
        1.0
    }

    fn show(&mut self, _: &egui::Context, new: Option<egui::FullOutput>, step: usize) -> bool {
        if let Some(mut out) = new {
            out.textures_delta.clear();
        }
        self.steps.insert(step);
        true
    }
}

/// On a thread of its own, as in the app: what a play or a pen sets for its thread stays there.
fn apart(f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join() {
        std::panic::resume_unwind(e);
    }
}

/// Plays a topic so many times: each time everything comes out as its words say, and every step is shown.
fn plays(id: &'static str, rounds: usize, on_tablet: bool) {
    apart(move || {
        crate::tablet::draw_as(on_tablet);
        let topic = topic(id);
        let mut reader = Reader::default();
        let mut stage = Stage::new(topic, context(), None, kernel(), &Settings::default(), &mut reader).unwrap();
        for _ in 0..rounds {
            assert_eq!(stage.round(), Ok(()), "{id}");
        }
        drop(stage);
        assert_eq!(reader.steps, (0..=topic.steps.len()).collect(), "{id}");
    });
}

macro_rules! each_topic {
    ($($name:ident $id:literal)*) => {
        $(#[test]
        fn $name() {
            plays($id, 1, false);
        })*

        #[test]
        fn every_topic_has_its_test() {
            assert_eq!(Guide::topics(), [$($id),*]);
        }
    };
}

each_topic! {
    plays_pick "pick"
    plays_box "box"
    plays_pull "pull"
    plays_round "round"
    plays_size "size"
    plays_wheel "wheel"
    plays_wheel_tap "wheel-tap"
    plays_draw "draw"
    plays_strokes "strokes"
    plays_curve "curve"
    plays_handle "handle"
    plays_points "points"
    plays_back "back"
    plays_turn "turn"
    plays_move "move"
    plays_quarter "quarter"
    plays_face "face"
    plays_undo "undo"
    plays_both "both"
}

#[test]
fn a_round_starts_afresh() {
    plays("undo", 3, false);
}

/// Leaves so many topics while the pen is down in them.
struct Leaver {
    topics: usize,
    down: usize,
    /// A topic comes up: its first frame is next.
    fresh: bool,
}

impl Audience for Leaver {
    fn scale(&self) -> f32 {
        1.0
    }

    fn show(&mut self, ctx: &egui::Context, new: Option<egui::FullOutput>, step: usize) -> bool {
        if let Some(mut out) = new {
            out.textures_delta.clear();
        }
        if std::mem::take(&mut self.fresh) {
            assert_eq!(step, 0, "each from its beginning");
        }
        self.down += usize::from(ctx.input(|i| i.pointer.primary_down()));
        if self.topics == 0 || self.down < 5 {
            return true;
        }
        assert!(step > 0);
        (self.topics, self.down, self.fresh) = (self.topics - 1, 0, true);
        false
    }
}

#[test]
fn another_topic_starts_in_the_middle_of_a_stroke() {
    apart(|| {
        let mut leaver = Leaver { topics: 3, down: 0, fresh: true };
        let mut stage = Stage::new(topic("pull"), context(), None, kernel(), &Settings::default(), &mut leaver).unwrap();
        for next in ["strokes", "box", "handle"] {
            assert_eq!(stage.round(), Err(Halt::Over), "{}", stage.topic.id);
            stage.turn_to(topic(next), &Settings::default()).unwrap();
        }
        assert_eq!(stage.round(), Ok(()));
    });
}

/// The two that need the most tools in the left column, which a tablet lays out for fingers.
#[test]
fn plays_on_a_tablet() {
    plays("strokes", 1, true);
    plays("both", 1, true);
}

/// The whole app without a window, by its own clock.
struct Desk {
    app: ShapeCraftApp,
    ctx: egui::Context,
    frame: eframe::Frame,
    touch: NativeTouch,
    began: Instant,
    now: f64,
    root: std::path::PathBuf,
    texts: Vec<(String, Rect)>,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Runs a test at a desk with an empty project, or with the projects screen.
fn at_desk(name: &'static str, project: bool, f: impl FnOnce(&mut Desk) + Send + 'static) {
    apart(move || f(&mut Desk::new(name, project)));
}

impl Desk {
    fn new(name: &str, project: bool) -> Self {
        let root = std::env::temp_dir().join(format!("shapecraft-guide-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let opts = Options {
            projects_root: root.clone(),
            control_port: None,
            open: None,
            new_project: project,
            native_menu: false,
            settings_file: None,
            hosted: false,
        };
        let ctx = egui::Context::default();
        let app = ShapeCraftApp::new(kernel(), opts, &ctx);
        let (frame, touch) = (eframe::Frame::_new_kittest(), NativeTouch::default());
        let mut d = Self { app, ctx, frame, touch, began: Instant::now(), now: 0.0, root, texts: Vec::new() };
        d.run(0.6);
        d
    }

    fn step(&mut self, events: Vec<Event>, pointers: Option<Vec<Pointer>>) {
        self.now += 1.0 / 60.0;
        let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)));
        let mut raw = egui::RawInput { screen_rect, time: Some(self.now), events, focused: true, ..Default::default() };
        if pointers.is_some() {
            self.touch.input_at(self.began + Duration::from_secs_f64(self.now), &mut raw, pointers, self.app.workspace());
        }
        let mut out = self.ctx.run_ui(raw, |ui| self.app.ui(ui, &mut self.frame));
        self.touch.after_frame(&self.ctx, self.app.workspace().is_some_and(|ws| ws.viewport_hot));
        out.textures_delta.clear();
        self.texts.clear();
        for s in &out.shapes {
            super::stage::texts(&s.shape, s.clip_rect, &mut self.texts);
        }
    }

    fn run(&mut self, secs: f64) {
        for _ in 0..(secs * 60.0) as usize {
            self.step(Vec::new(), Some(Vec::new()));
        }
    }

    fn click(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for e in [Event::PointerMoved(at), button(true), button(false)] {
            self.step(vec![e], None);
        }
        self.run(0.4);
    }

    /// One pointer down, along to another place and up.
    fn drag(&mut self, tool: PointerTool, from: Pos2, by: Vec2) {
        let p = |phase, pos| Some(vec![Pointer { tool, id: 3, phase, pos, button: 0 }]);
        self.step(Vec::new(), p(PointerPhase::Down, from));
        for k in 1..=20 {
            self.step(Vec::new(), p(PointerPhase::Move, from + by * (k as f32 / 20.0)));
        }
        self.step(Vec::new(), p(PointerPhase::Up, from + by));
        for _ in 0..30 {
            self.step(Vec::new(), Some(Vec::new()));
        }
    }

    fn at(&self, text: &str) -> Option<Pos2> {
        self.texts.iter().rfind(|(t, _)| t == text).map(|(_, r)| r.center())
    }

    fn press(&mut self, text: &str) {
        let at = self.at(text).unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts));
        self.click(at);
    }

    fn toggle(&mut self, params: Value) -> Result<Value, String> {
        let mut all = json!({ "panel": "guide" });
        all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let said = self.app.control_call("ui.toggle", &all);
        // (It grows out of a point, and closing goes back into it.)
        self.run(0.6);
        said
    }

    fn card(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(super::card::id())).unwrap()
    }
}

#[test]
fn the_control_channel_opens_it_at_a_topic() {
    at_desk("control", false, |d| {
        assert_eq!(d.toggle(json!({})), Ok(json!({ "open": true, "topic": null })));
        assert!(d.at("Pen and Touch Guide").is_some());
        assert_eq!(d.toggle(json!({ "topic": "handle" })), Ok(json!({ "open": true, "topic": "handle" })));
        assert!(d.at("The green handle").is_some() && d.at("11 / 19").is_some());
        assert!(d.toggle(json!({ "topic": "nothing" })).unwrap_err().contains("wheel-tap"));
        assert_eq!(d.toggle(json!({})), Ok(json!({ "open": false, "topic": "handle" })));
        assert!(d.at("The green handle").is_none());
    });
}

#[test]
fn a_click_goes_from_the_list_to_each_topic_and_back() {
    at_desk("clicks", true, |d| {
        d.app.workspace().unwrap().app_request = Some(AppAction::PenGuide);
        d.run(0.2);
        d.press("Tap to pick");
        assert!(d.at("One tap on a face or an edge picks it.").is_some());
        for t in &TOPICS[1..] {
            d.press("Next");
            assert!(d.at(t.title).is_some() && d.at(t.steps[0]).is_some(), "{}", t.id);
        }
        // After the last one comes the list again; before the first one as well.
        d.press("Next");
        assert!(d.at("Pen and Touch Guide").is_some());
        d.press("Tap to pick");
        d.press("Previous");
        assert!(d.at("Pen and Touch Guide").is_some());
        // Esc is for the drawing beside it.
        let esc = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        d.step(vec![esc], None);
        d.run(0.2);
        assert!(d.at("Pen and Touch Guide").is_some());
        let card = d.card();
        d.click(pos2(card.right() - 24.0, card.top() + 24.0));
        d.run(0.3);
        assert!(d.at("Pen and Touch Guide").is_none());
    });
}

#[test]
fn its_head_moves_it_and_stays_in_reach() {
    at_desk("moves", true, |d| {
        d.toggle(json!({})).unwrap();
        let was = d.card();
        d.drag(PointerTool::Pen, was.left_top() + vec2(150.0, 20.0), vec2(-300.0, 60.0));
        let moved = d.card().min - was.min;
        assert!((moved - vec2(-300.0, 60.0)).length() < 12.0, "{moved:?}");
        d.drag(PointerTool::Finger, d.card().left_top() + vec2(150.0, 20.0), vec2(-1200.0, 1200.0));
        let c = d.card();
        assert!(c.right() > 60.0 && c.top() < 880.0, "{c:?}");
    });
}

#[test]
fn all_of_it_is_in_the_window_when_it_opens_or_grows() {
    at_desk("fits", true, |d| {
        let within = |d: &Desk| Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0)).contains_rect(d.card());
        let sink = |d: &mut Desk| {
            d.drag(PointerTool::Pen, d.card().left_top() + vec2(150.0, 20.0), vec2(-200.0, 500.0));
            assert!(!within(d), "it can be dragged half out");
        };
        d.toggle(json!({})).unwrap();
        assert!(within(d));
        sink(d);
        d.click(d.card().right_top() + vec2(-58.0, 24.0));
        assert!(d.card().width() > 700.0 && within(d), "bigger: {:?}", d.card());
        sink(d);
        d.toggle(json!({})).unwrap();
        d.toggle(json!({})).unwrap();
        assert!(within(d), "opened again: {:?}", d.card());
    });
}

#[test]
fn what_lies_under_it_feels_no_pen_and_no_finger() {
    at_desk("under", true, |d| {
        let ws = d.app.workspace().unwrap();
        ws.session.execute("sketch", &json!({ "plane": "xy" })).unwrap();
        ws.start_tool(ToolKind::Line);
        d.run(0.8);
        // A line where the card is going to be.
        d.drag(PointerTool::Pen, pos2(960.0, 330.0), vec2(120.0, 60.0));
        d.toggle(json!({})).unwrap();
        d.run(0.8);
        // (And the panel that has the focus: the list on the right lies half under the card.)
        let look = |d: &mut Desk| {
            let focus = d.ctx.data(|m| m.get_temp::<egui::Id>(egui::Id::unique("panel-focus")));
            let ws = d.app.workspace().unwrap();
            let curves = ws.session.active_sketch().map_or(0, |s| s.entities.len());
            (ws.camera.back(), ws.camera.target, curves, ws.wheel.is_some(), focus)
        };
        let was = look(d);
        assert!(was.2 == 1 && d.app.workspace().unwrap().show_history);
        let (on, beside) = (d.card().center(), d.card().left_center() - vec2(420.0, 60.0));
        assert!(d.card().contains(pos2(1020.0, 360.0)));
        // A finger and the pen scroll the list; the pen held still opens no wheel there.
        for tool in [PointerTool::Finger, PointerTool::Pen] {
            let y = d.at("Pull a face").unwrap().y;
            d.drag(tool, on, vec2(0.0, -120.0));
            assert_eq!(look(d), was, "{tool:?}");
            assert!(d.at("Pull a face").is_none_or(|p| p.y < y - 60.0), "{tool:?} doesn't scroll");
            d.drag(tool, on, vec2(0.0, 400.0));
            assert_eq!(look(d), was, "{tool:?}");
        }
        let rests = |phase| Some(vec![Pointer { tool: PointerTool::Pen, id: 3, phase, pos: on, button: 0 }]);
        d.step(Vec::new(), rests(PointerPhase::Down));
        for _ in 0..70 {
            d.step(Vec::new(), Some(Vec::new()));
        }
        assert_eq!(look(d), was, "held still");
        d.step(Vec::new(), rests(PointerPhase::Up));
        // Rubbing out, over the line under the card. (The pen's other end is this tool.)
        d.app.workspace().unwrap().start_tool(ToolKind::Trim);
        d.run(0.2);
        // (From the gap between two groups of the column on the right: a stroke that starts on a button does nothing.)
        let rub = |d: &mut Desk| d.drag(PointerTool::Pen, pos2(1060.0, 335.0), vec2(0.0, 110.0));
        rub(d);
        assert_eq!(look(d), was, "rubbed over the card");
        d.toggle(json!({})).unwrap();
        d.run(0.4);
        rub(d);
        assert_eq!(look(d).2, 0, "and without it the line goes");
        d.app.workspace().unwrap().start_tool(ToolKind::Line);
        d.run(0.2);
        d.toggle(json!({ "topic": "pick" })).unwrap();
        // Beside it both do what they always do.
        d.drag(PointerTool::Pen, beside, vec2(160.0, 90.0));
        assert_eq!(look(d).2, 1, "the pen draws a line");
        d.drag(PointerTool::Finger, beside, vec2(160.0, 90.0));
        assert!(look(d).0.distance(was.0) > 0.1, "a finger turns the view");
    });
}

#[test]
fn pen_settings_open_from_it_on_both_screens() {
    for project in [true, false] {
        at_desk(if project { "prefs" } else { "prefs-home" }, project, move |d| {
            d.toggle(json!({ "topic": "back" })).unwrap();
            d.press("Pen Settings…");
            d.run(0.4);
            assert!(d.at("Hold still for a wheel of actions around the tip").is_some(), "{project}: {:?}", d.texts);
        });
    }
}

#[test]
fn search_commands_finds_it() {
    at_desk("search", true, |d| {
        d.app.workspace().unwrap().ui_action(crate::workspace::toolbar::UiAction::Search);
        d.run(0.3);
        d.step(vec![Event::Text("pen and".into())], None);
        d.run(0.3);
        d.press("Pen and Touch Guide");
        assert!(d.at("Tap to pick").is_some());
    });
}

fn place(id: &str) -> usize {
    TOPICS.iter().position(|t| t.id == id).unwrap()
}

/// Looks until it's so, for half a minute at most.
fn until(player: &Player, topic: usize, so: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    while !so() && began.elapsed() < Duration::from_secs(30) {
        player.watch(topic, [360, 266], &Settings::default());
        std::thread::sleep(Duration::from_millis(5));
    }
    so()
}

/// From topic to topic it's always the watched one's picture.
#[test]
fn the_picture_goes_with_the_topic() {
    let Ok(rs) = crate::tablet::test_gpu() else { return };
    let player = Player::start(&rs, kernel(), &Settings::default(), &egui::Context::default());
    let (turn, both) = (place("turn"), place("both"));
    let mut took = Vec::new();
    for k in [turn, both, both, turn] {
        let began = Instant::now();
        player.watch(k, [360, 266], &Settings::default());
        assert!(player.shown().is_none(), "not the last topic's");
        assert!(until(&player, k, || player.shown().is_some()));
        took.push(began.elapsed().as_millis());
        // (From its beginning: on a busy computer that may be over when it's looked at.)
        assert!(player.shown().is_some_and(|(step, _, n)| step <= 1 && n == 1) && !player.resting());
        assert!(until(&player, k, || player.shown().is_some_and(|s| s.0 == 1)), "it plays");
        player.set_resting(true);
        // Back to the list before the next one.
        player.leave();
    }
    println!("the first picture of each: {took:?} ms");
    player.end();
    let began = Instant::now();
    while !player.ended() && began.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(player.ended());
}

/// The picture plays while someone looks at it, and only then.
#[test]
fn the_picture_rests_when_nobody_looks() {
    let Ok(rs) = crate::tablet::test_gpu() else { return };
    let (px, turn) = ([360, 266], place("turn"));
    let player = Player::start(&rs, kernel(), &Settings::default(), &egui::Context::default());
    let look = |looking: bool| {
        if looking {
            player.watch(turn, px, &Settings::default());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    // Something moves before long. (A play has its pauses.)
    let plays = || {
        let (was, began) = (player.painted(), Instant::now());
        while player.painted() < was + 5 && began.elapsed() < Duration::from_secs(30) {
            look(true);
        }
        player.painted() >= was + 5
    };
    // Before long nothing moves for longer than any pause of a play lasts.
    let stands = |looking: bool| {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(30) {
            let (was, since) = (player.painted(), Instant::now());
            while player.painted() == was && since.elapsed() < Duration::from_millis(2000) {
                look(looking);
            }
            if player.painted() == was {
                return true;
            }
        }
        false
    };
    assert!(until(&player, turn, || player.shown().is_some_and(|s| s.0 == 1)) && !player.resting());
    assert!(plays(), "it plays");
    player.set_resting(true);
    assert!(stands(true), "it rests");
    player.set_resting(false);
    assert!(plays(), "it plays on");
    assert!(stands(false), "nobody looks");
    assert!(plays(), "someone looks again");
}

/// Writes every so many frames as a picture: `SHAPECRAFT_GUIDE_PICTURES` names the folder, `SHAPECRAFT_GUIDE_TOPICS` the
/// topics (all of them otherwise).
struct Pictures {
    canvas: Canvas,
    dir: std::path::PathBuf,
    name: &'static str,
    n: usize,
    every: usize,
    scale: f32,
}

impl Audience for Pictures {
    fn scale(&self) -> f32 {
        self.scale
    }

    fn show(&mut self, ctx: &egui::Context, new: Option<egui::FullOutput>, step: usize) -> bool {
        if let Some(mut out) = new {
            let ppp = out.pixels_per_point;
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), ppp);
            let px = [(SEEN.right() * ppp).round() as u32, (SEEN.bottom() * ppp).round() as u32];
            self.canvas.paint(&prims, &out.textures_delta, px, ppp);
            out.textures_delta.clear();
        }
        if self.n.is_multiple_of(self.every)
            && let Some(([w, h], px)) = self.canvas.read()
        {
            crate::app::write_rgba(&self.dir.join(format!("{}-{:04}-{step}.png", self.name, self.n)), w, h, &px).unwrap();
        }
        self.n += 1;
        true
    }
}

/// Pictures of the card itself: `SHAPECRAFT_GUIDE_PICTURES` names the folder.
#[test]
#[ignore = "writes pictures of the guide's card to look at"]
fn card_pictures() {
    let dir = std::path::PathBuf::from(std::env::var("SHAPECRAFT_GUIDE_PICTURES").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    crate::theme::set_light(std::env::var_os("SHAPECRAFT_GUIDE_LIGHT").is_some());
    let rs = crate::tablet::test_gpu().unwrap();
    let ctx = context();
    let (mut canvas, mut guide, kernel) = (Canvas::new(rs.clone()), Guide::default(), kernel());
    let settings = Settings { show_grid: true, ..Settings::default() };
    let size = egui::vec2(1000.0, 800.0);
    let began = std::time::Instant::now();
    let mut shoot = |guide: &mut Guide, name: &str, secs: f64, scroll: f32| {
        let until = began.elapsed().as_secs_f64() + secs;
        let mut first = true;
        loop {
            let now = began.elapsed().as_secs_f64();
            let mut events = Vec::new();
            if std::mem::take(&mut first) {
                events.push(egui::Event::PointerMoved(egui::pos2(720.0, 400.0)));
                if scroll != 0.0 {
                    let wheel = egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -scroll),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: egui::Modifiers::NONE,
                    };
                    events.push(wheel);
                }
            }
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(now),
                events,
                ..Default::default()
            };
            raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
            let mut out = ctx.run_ui(raw, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0.0, crate::theme::Tokens::window());
                super::home_card(ui, egui::Rect::from_min_size(egui::pos2(60.0, 120.0), egui::vec2(170.0, 219.0)));
                guide.ui(ui, Some(&rs), &kernel, &settings);
            });
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), 1.5);
            canvas.paint(&prims, &out.textures_delta, [(size.x * 1.5) as u32, (size.y * 1.5) as u32], 1.5);
            out.textures_delta.clear();
            if now >= until {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        let ([w, h], px) = canvas.read().unwrap();
        crate::app::write_rgba(&dir.join(format!("{name}.png")), w, h, &px).unwrap();
    };
    guide.open(None);
    shoot(&mut guide, "list", 0.4, 0.0);
    shoot(&mut guide, "list-end", 1.0, 3000.0);
    guide.open(Some("handle"));
    shoot(&mut guide, "handle", 5.2, 0.0);
    guide.open(Some("strokes"));
    shoot(&mut guide, "strokes", 6.0, 0.0);
    guide.open(Some("back"));
    shoot(&mut guide, "back", 3.4, 3000.0);
    guide.wide = true;
    guide.open(Some("move"));
    shoot(&mut guide, "wide", 3.0, 0.0);
}

#[test]
#[ignore = "writes pictures of the guide to look at"]
fn pictures() {
    let dir = std::path::PathBuf::from(std::env::var("SHAPECRAFT_GUIDE_PICTURES").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let only = std::env::var("SHAPECRAFT_GUIDE_TOPICS").unwrap_or_default();
    // As on a tablet, or in another language.
    crate::tablet::draw_as(std::env::var_os("SHAPECRAFT_GUIDE_TABLET").is_some());
    crate::i18n::set(&std::env::var("SHAPECRAFT_GUIDE_LANGUAGE").unwrap_or_default());
    let every = std::env::var("SHAPECRAFT_GUIDE_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(10);
    crate::theme::set_light(std::env::var_os("SHAPECRAFT_GUIDE_LIGHT").is_some());
    let mut lost = Vec::new();
    for topic in TOPICS.iter().filter(|t| only.is_empty() || only.split(',').any(|o| o == t.id)) {
        let rs = crate::tablet::test_gpu().unwrap();
        let ctx = context();
        let mut pictures = Pictures { canvas: Canvas::new(rs.clone()), dir: dir.clone(), name: topic.id, n: 0, every, scale: 1.0 };
        let mut stage =
            Stage::new(topic, ctx, Some(rs), kernel(), &Settings { show_grid: true, ..Settings::default() }, &mut pictures).unwrap();
        let end = stage.round();
        println!("{}: {end:?}", topic.id);
        if end.is_err() {
            lost.push(topic.id);
        }
    }
    assert!(lost.is_empty(), "{lost:?}");
}
