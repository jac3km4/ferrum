#![allow(clippy::unwrap_used, clippy::expect_used, clippy::similar_names)]

use ferrum_scripting::load_menu_dat;
use ferrum_testkit::DatBuilder;
use ferrum_vm::{DataType, Instruction};

#[test]
fn menu_dat_loader_populates_main_and_ingame_menu_items() {
    let mut b = DatBuilder::new();
    let c_menu = b.add_class("C_MENU");
    let c_item = b.add_class("C_MENU_ITEM");
    let m_backpic = b.add_member(c_menu, "BACKPIC", DataType::String, 1);
    let m_items = b.add_member(c_menu, "ITEMS", DataType::String, 4);
    let m_text = b.add_member(c_item, "TEXT", DataType::String, 1);
    let m_font = b.add_member(c_item, "FONTNAME", DataType::String, 1);
    let m_posx = b.add_member(c_item, "POSX", DataType::Int, 1);
    let m_posy = b.add_member(c_item, "POSY", DataType::Int, 1);
    let m_dimx = b.add_member(c_item, "DIMX", DataType::Int, 1);
    let m_dimy = b.add_member(c_item, "DIMY", DataType::Int, 1);
    let m_flags = b.add_member(c_item, "FLAGS", DataType::Int, 1);
    let s_back = b.add_string("BACK_START", vec!["STARTSCREEN.TGA".into()], true);
    let s_game_back = b.add_string("BACK_INGAME", vec!["MENU_INGAME.TGA".into()], true);
    let s_new = b.add_string("TXT_NEW", vec!["New Game".into()], true);
    let s_resume = b.add_string("TXT_RESUME", vec!["Resume".into()], true);
    let s_font = b.add_string("FONT_OLD", vec!["FONT_OLD_10_WHITE.FNT".into()], true);
    let s_new_id = b.add_string("ID_NEW", vec!["MENUITEM_MAIN_NEWGAME".into()], true);
    let s_resume_id = b.add_string("ID_RESUME", vec!["MENUITEM_MAIN_RESUME".into()], true);
    for (name, txt) in [
        ("MENUITEM_MAIN_NEWGAME", s_new),
        ("MENUITEM_MAIN_RESUME", s_resume),
    ] {
        b.add_instance_def(
            name,
            c_item,
            &[
                Instruction::PushV(txt),
                Instruction::PushV(m_text),
                Instruction::MovS,
                Instruction::PushV(s_font),
                Instruction::PushV(m_font),
                Instruction::MovS,
                Instruction::PushI(100),
                Instruction::PushV(m_posx),
                Instruction::MovI,
                Instruction::PushI(200),
                Instruction::PushV(m_posy),
                Instruction::MovI,
                Instruction::PushI(1000),
                Instruction::PushV(m_dimx),
                Instruction::MovI,
                Instruction::PushI(300),
                Instruction::PushV(m_dimy),
                Instruction::MovI,
                Instruction::PushI(1),
                Instruction::PushV(m_flags),
                Instruction::MovI,
                Instruction::Rsr,
            ],
        );
    }
    b.add_instance_def(
        "MENU_MAIN",
        c_menu,
        &[
            Instruction::PushV(s_back),
            Instruction::PushV(m_backpic),
            Instruction::MovS,
            Instruction::PushV(s_new_id),
            Instruction::PushVv {
                symbol: m_items,
                index: 0,
            },
            Instruction::MovS,
            Instruction::PushV(s_resume_id),
            Instruction::PushVv {
                symbol: m_items,
                index: 1,
            },
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );
    b.add_instance_def(
        "MENU_INGAME",
        c_menu,
        &[
            Instruction::PushV(s_game_back),
            Instruction::PushV(m_backpic),
            Instruction::MovS,
            Instruction::PushV(s_resume_id),
            Instruction::PushVv {
                symbol: m_items,
                index: 0,
            },
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );
    let screens = load_menu_dat(&b.build()).expect("MENU.DAT parses");
    assert_eq!(
        screens.len(),
        2,
        "expected main + ingame screens: {screens:?}"
    );
    let main = screens.iter().find(|s| s.name == "MENU_MAIN").unwrap();
    assert_eq!(main.back_pic, "STARTSCREEN.TGA");
    assert_eq!(main.items.len(), 2);
    assert_eq!(main.items[0].text, "New Game");
    assert!(main.items[0].selectable);
    let ingame = screens.iter().find(|s| s.name == "MENU_INGAME").unwrap();
    assert_eq!(ingame.back_pic, "MENU_INGAME.TGA");
    assert_eq!(ingame.items[0].text, "Resume");
}
