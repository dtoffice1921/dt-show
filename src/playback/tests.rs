//! Playback decisions, with a scripted player in place of AVFoundation.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use egui::{Color32, ColorImage};

use super::*;
use crate::live::Live;
use crate::model::{Cursor, Item, ItemKind, Show};

#[derive(Default)]
struct State {
    path: PathBuf,
    video: bool,
    playing: bool,
    position: f64,
    volume: f32,
    seeks: Vec<f64>,
    end: bool,
    frames: usize,
}

struct ScriptedPlayer(Rc<RefCell<State>>);

impl Player for ScriptedPlayer {
    fn status(&self) -> Status {
        Status::Ready
    }
    fn play(&mut self) {
        self.0.borrow_mut().playing = true;
    }
    fn pause(&mut self) {
        self.0.borrow_mut().playing = false;
    }
    fn position(&self) -> f64 {
        self.0.borrow().position
    }
    fn duration(&self) -> Option<f64> {
        Some(10.0)
    }
    fn seek(&mut self, secs: f64) {
        let mut s = self.0.borrow_mut();
        s.position = secs;
        s.end = false;
        s.seeks.push(secs);
    }
    fn set_volume(&mut self, volume: f32) {
        self.0.borrow_mut().volume = volume;
    }
    fn at_end(&self) -> bool {
        self.0.borrow().end
    }
    fn take_frame(&mut self) -> Option<ColorImage> {
        let mut s = self.0.borrow_mut();
        if !s.video {
            return None;
        }
        s.frames += 1;
        Some(ColorImage::filled([4, 2], Color32::BLUE))
    }
}

type Opened = Rc<RefCell<Vec<Rc<RefCell<State>>>>>;

fn scripted() -> (Playback, Opened) {
    let opened: Opened = Rc::default();
    let log = opened.clone();
    let opener: Opener = Box::new(move |path: &Path, video: bool| {
        if path.ends_with("hong.mp4") {
            return Err("tệp hỏng".into());
        }
        let state = Rc::new(RefCell::new(State {
            path: path.to_path_buf(),
            video,
            ..State::default()
        }));
        log.borrow_mut().push(state.clone());
        Ok(Box::new(ScriptedPlayer(state)) as Box<dyn Player>)
    });
    (Playback::with_opener(opener), opened)
}

fn show() -> Show {
    let mut music = ItemKind::audio("nhac-nen.mp3".into());
    if let ItemKind::Audio { volume, .. } = &mut music {
        *volume = 0.5;
    }
    Show {
        items: vec![
            Item::new("Nhạc đón khách", music),
            Item::new("Chào mừng", ItemKind::default_text()),
            Item::new("Phim", ItemKind::video("phim.mp4".into())),
            Item::new("Hỏng", ItemKind::video("hong.mp4".into())),
        ],
        ..Show::default()
    }
}

struct Rig {
    ctx: egui::Context,
    show: Show,
    live: Live,
    playback: Playback,
    opened: Opened,
}

impl Rig {
    fn new() -> Self {
        let (playback, opened) = scripted();
        let live = Live {
            presenting: true,
            ..Live::default()
        };
        Self {
            ctx: egui::Context::default(),
            show: show(),
            live,
            playback,
            opened,
        }
    }
    fn go(&mut self, index: usize) {
        self.live
            .go_to(&self.show.items, Some(Cursor { index, step: 0 }));
        self.tick();
    }
    /// One frame, long enough for the test fades to finish.
    fn tick(&mut self) {
        std::thread::sleep(Duration::from_millis(3));
        self.playback.sync(&self.ctx, &self.show, &self.live);
    }
    fn player(&self, n: usize) -> Rc<RefCell<State>> {
        self.opened.borrow()[n].clone()
    }
    fn opened(&self) -> usize {
        self.opened.borrow().len()
    }
}

#[test]
fn video_plays_while_live_and_restarts_on_a_new_take() {
    let mut rig = Rig::new();
    rig.go(2);
    let video_id = rig.show.items[2].id;
    let p = rig.player(0);
    assert!(p.borrow().video && p.borrow().playing);
    assert!(p.borrow().path.ends_with("phim.mp4"));
    assert!(
        rig.playback.frame(video_id).is_some(),
        "khung hình đã lên texture"
    );

    rig.go(1);
    assert!(rig.playback.main_info().is_none());
    assert!(
        rig.playback.frame(video_id).is_some(),
        "giữ khung cuối cho hiệu ứng chuyển cảnh"
    );
    rig.tick();
    assert!(!p.borrow().playing, "tiếng video tắt dần rồi dừng");

    rig.go(2);
    assert_eq!(rig.opened(), 2, "chiếu lại thì phát lại từ đầu");
    rig.tick();
    assert_eq!(rig.opened(), 2, "không mở lại mỗi khung hình");
}

#[test]
fn end_of_video_loops_or_finishes() {
    let mut rig = Rig::new();
    rig.go(2);
    let id = rig.show.items[2].id;
    let p = rig.player(0);
    p.borrow_mut().position = 7.5;
    assert_eq!(
        rig.playback.remaining(id),
        Some(Duration::from_millis(2500))
    );

    p.borrow_mut().end = true;
    rig.tick();
    assert!(rig.playback.finished(id));
    assert!(!p.borrow().playing);

    rig.playback.toggle_pause_main();
    rig.tick();
    assert!(
        !rig.playback.finished(id),
        "bấm phát sau khi hết thì phát lại"
    );
    assert_eq!(p.borrow().seeks, vec![0.0]);

    if let ItemKind::Video { looping, .. } = &mut rig.show.items[2].kind {
        *looping = true;
    }
    p.borrow_mut().end = true;
    rig.tick();
    assert!(!rig.playback.finished(id), "video lặp thì quay lại đầu");
    assert_eq!(p.borrow().seeks, vec![0.0, 0.0]);
    assert_eq!(
        rig.playback.remaining(id),
        None,
        "video lặp không có giờ còn lại"
    );
}

#[test]
fn blackout_holds_the_video() {
    let mut rig = Rig::new();
    rig.go(2);
    let p = rig.player(0);
    rig.live.blackout = true;
    rig.tick();
    assert!(!p.borrow().playing);
    rig.live.blackout = false;
    rig.tick();
    assert!(p.borrow().playing);
}

#[test]
fn background_music_survives_item_changes_and_ducks_under_video() {
    let mut rig = Rig::new();
    rig.go(0);
    let music_id = rig.show.items[0].id;
    let m = rig.player(0);
    assert!(!m.borrow().video && m.borrow().playing);
    assert!(
        rig.playback.main_info().is_none(),
        "nhạc nền không chiếm khe chính"
    );
    assert_eq!(rig.playback.music_info().unwrap().item, music_id);

    rig.go(1);
    rig.tick();
    assert!(m.borrow().playing, "chuyển mục nhạc vẫn phát");
    assert_eq!(m.borrow().volume, 0.5);

    rig.go(2);
    rig.tick();
    assert_eq!(m.borrow().volume, 0.0, "nhạc nhỏ lại khi video có tiếng");
    rig.go(1);
    rig.tick();
    rig.tick();
    assert_eq!(m.borrow().volume, 0.5, "hết video nhạc to lại");

    // Stopping while the music item itself is live must not restart it.
    rig.go(0);
    rig.playback.stop_music();
    rig.tick();
    rig.tick();
    assert!(rig.playback.music_info().is_none());
    assert_eq!(rig.opened(), 2, "mở 1 nhạc + 1 video, không mở lại nhạc");
}

#[test]
fn music_can_start_before_the_show_and_deleting_the_item_stops_it() {
    let mut rig = Rig::new();
    rig.live = Live::default();
    let id = rig.show.items[0].id;
    rig.playback
        .start_music(id, Path::new("nhac-nen.mp3"))
        .unwrap();
    rig.tick();
    assert!(rig.player(0).borrow().playing, "phát được khi chưa chiếu");
    rig.show.items.remove(0);
    rig.tick();
    assert!(rig.playback.music_info().is_none());
}

#[test]
fn broken_file_reports_once_without_retrying() {
    let mut rig = Rig::new();
    rig.go(3);
    let id = rig.show.items[3].id;
    rig.tick();
    rig.tick();
    assert_eq!(rig.playback.error(id), Some("tệp hỏng"));
    assert_eq!(rig.opened(), 0);
    assert!(rig.playback.main_info().is_none());
}

#[test]
fn music_attached_to_a_slide_follows_its_settings() {
    use crate::model::ItemMusic;
    let mut rig = Rig::new();
    // Item 1 (text) carries music that keeps playing; item 4 carries music that stops.
    rig.show.items[1].music = Some(ItemMusic::new("kem-theo.mp3".into()));
    let mut short = ItemMusic::new("chi-muc-nay.mp3".into());
    short.keep_playing = false;
    short.volume = 0.3;
    rig.show
        .items
        .push(Item::new("Ảnh có nhạc", ItemKind::default_text()));
    rig.show.items[4].music = Some(short);

    rig.go(1);
    let first = rig.player(0);
    assert!(first.borrow().path.ends_with("kem-theo.mp3"));
    assert!(first.borrow().playing);
    assert!(
        rig.playback.main_info().is_none(),
        "nhạc kèm ở khe nhạc nền"
    );

    rig.go(1);
    assert_eq!(
        rig.opened(),
        1,
        "chiếu lại cùng mục không mở lại bài đang phát"
    );

    // Leaving the item: music that keeps playing goes on.
    rig.go(0);
    rig.tick();
    assert_eq!(
        rig.playback.music_info().unwrap().item,
        rig.show.items[0].id
    );
    assert_eq!(rig.opened(), 2, "mục nhạc nền thay bài");
    rig.tick();
    assert!(!first.borrow().playing, "bài cũ tắt dần");

    // Music that belongs to its item only stops when the show moves on.
    rig.go(4);
    let short = rig.player(2);
    rig.tick();
    assert!(short.borrow().playing);
    assert_eq!(short.borrow().volume, 0.3);
    rig.go(1);
    rig.tick();
    let now = rig.playback.music_info().unwrap();
    assert_eq!(now.item, rig.show.items[1].id, "mục 1 lại có nhạc kèm");
    rig.go(4);
    rig.tick();
    rig.go(0);
    rig.tick();
    rig.go(2);
    rig.tick();
    rig.tick();
    // Removing the attached music stops it.
    rig.go(1);
    rig.tick();
    assert!(rig.playback.music_info().is_some());
    rig.show.items[1].music = None;
    rig.tick();
    assert!(rig.playback.music_info().is_none());

    // Leaving an item whose music should not carry on.
    rig.go(4);
    rig.tick();
    assert!(rig.playback.music_info().is_some());
    rig.go(2);
    rig.tick();
    assert!(
        rig.playback.music_info().is_none(),
        "nhạc chỉ cho mục này thì dừng khi chuyển mục"
    );
}
