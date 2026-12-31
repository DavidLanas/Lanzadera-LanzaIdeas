//! Herramientas de la vista STEP: compases conservados, duplicar, copiar/pegar y mover filas.
use caja_core::pattern::Cell;
use caja_core::session::*;

const HIT: Cell = Cell { vel: 99, ghost: false };

fn session() -> Session {
    let mut s = Session::builtin();
    s.sync(ParamSnap::default());
    s
}

fn set_bars(s: &mut Session, bars: i32) {
    let mut p = s.snap();
    p.bars_idx = idx_from_bars(bars);
    s.sync(p);
}

fn bar(s: &Session, b: usize) -> Vec<Vec<Cell>> {
    s.pattern.cell.iter().map(|r| r[b * 16..(b + 1) * 16].to_vec()).collect()
}

#[test]
fn alargar_conserva_las_ediciones_manuales() {
    let mut s = session();
    s.clear_region(&[0], 0, 32);
    s.set_slot_cell(0, 12, 3, HIT);
    let before = (bar(&s, 0), bar(&s, 1));
    set_bars(&mut s, 4);
    assert_eq!(s.pattern.bars, 4);
    assert_eq!((bar(&s, 0), bar(&s, 1)), before);
    assert!(s.pattern.cell.iter().any(|r| r[32..64].iter().any(Cell::on)));
}

#[test]
fn compases_vacios_y_acortar_no_pierde_nada() {
    let mut s = session();
    s.empty_new_bars = true;
    set_bars(&mut s, 4);
    assert!(s.pattern.cell.iter().all(|r| r[32..64].iter().all(|c| !c.on())));
    s.set_slot_cell(0, 3, 50, HIT);
    let full = s.pattern.clone();
    set_bars(&mut s, 1);
    set_bars(&mut s, 2);
    set_bars(&mut s, 4);
    assert_eq!(s.pattern, full);
}

#[test]
fn duplicar_usa_los_vacios_o_alarga() {
    let mut s = session();
    let (a, b) = (bar(&s, 0), bar(&s, 1));
    assert_eq!(s.duplicate_bars(None), Ok((2, 2)));
    assert_eq!((s.pattern.bars, bar(&s, 2), bar(&s, 3)), (4, a.clone(), b.clone()));
    let mut s = session();
    assert_eq!(s.duplicate_bars(Some(1)), Ok((2, 1)));
    assert_eq!((s.pattern.bars, bar(&s, 2)), (3, b.clone()));
    let mut s = session();
    s.empty_new_bars = true;
    set_bars(&mut s, 4);
    assert_eq!(s.duplicate_bars(Some(0)), Ok((2, 1)));
    assert_eq!(s.duplicate_bars(Some(1)), Ok((3, 1)));
    assert_eq!((s.pattern.bars, bar(&s, 2), bar(&s, 3)), (4, a, b));
    set_bars(&mut s, 8);
    s.duplicate_bars(None).unwrap();
    assert!(s.duplicate_bars(None).is_err());
}

#[test]
fn mover_copiar_y_pegar_filas() {
    let mut s = session();
    s.clear_region(&[2, 9], 0, 32);
    s.set_slot_cell(0, 2, 4, HIT);
    assert_eq!(s.move_row(2, 9, 0, 32, false), 1);
    assert!(!s.pattern.cell[2][4].on() && s.pattern.cell[9][4] == HIT);
    let clip = s.copy_region(&[9], 0, 16);
    s.paste_region(&clip, 16, Some(2));
    assert_eq!(s.pattern.cell[2][20], HIT);
}

#[test]
fn guardar_y_abrir_mantiene_el_largo_y_las_ediciones() {
    for bars in [1, 3, 4, 8] {
        let mut a = session();
        a.empty_new_bars = true;
        set_bars(&mut a, bars);
        a.toggle_cell(0, bars as usize * 16 - 1, false);
        let json = a.to_state_json();
        let mut b = session();
        let cur = b.snap();
        b.load_state_json(&json, cur).unwrap();
        assert_eq!(b.pattern, a.pattern, "{bars} compases");
        assert!(b.empty_new_bars);
    }
}
