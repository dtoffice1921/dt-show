//! Sample show loaded on first launch; it needs no media files.

use crate::model::{Item, ItemKind, Show, Transition, TransitionKind};

pub fn demo_show() -> Show {
    let mut items = vec![
        Item::new(
            "Đón khách",
            ItemKind::Section {
                color: [232, 74, 39],
            },
        ),
        Item::new(
            "Đếm ngược trước giờ khai mạc",
            ItemKind::Countdown {
                label: "Chương trình bắt đầu sau".into(),
                seconds: 300,
                auto_advance: true,
                background: [10, 12, 20],
            },
        ),
        Item::new(
            "Chào mừng",
            ItemKind::Text {
                text: "Tiệc tất niên 2026\nChào mừng quý vị!".into(),
                size: 110.0,
                color: [255, 255, 255],
                background: [120, 20, 30],
            },
        ),
        Item::new(
            "Phần chính",
            ItemKind::Section {
                color: [60, 140, 255],
            },
        ),
        Item::new(
            "Giới thiệu diễn giả",
            ItemKind::Text {
                text: "Phát biểu khai mạc".into(),
                size: 96.0,
                color: [20, 24, 32],
                background: [245, 243, 238],
            },
        ),
        Item::new(
            "Bảng trắng",
            ItemKind::Whiteboard {
                background: [250, 250, 248],
            },
        ),
        Item::new(
            "Giải lao",
            ItemKind::Section {
                color: [60, 190, 110],
            },
        ),
        Item::new(
            "Đồng hồ",
            ItemKind::Clock {
                background: [8, 8, 12],
            },
        ),
        Item::new("Màn đen", ItemKind::Blank { color: [0, 0, 0] }),
    ];
    items[2].notes = "Mời MC lên sân khấu.\nNhắc khách tắt chuông điện thoại.".into();
    items[4].notes = "Ông Nguyễn Văn A — Giám đốc điều hành.\nThời lượng: 5 phút.".into();
    items[4].transition = Transition {
        kind: TransitionKind::Slide,
        duration_secs: 0.5,
    };
    Show {
        title: "Chương trình mẫu".into(),
        items,
        ..Show::default()
    }
}
