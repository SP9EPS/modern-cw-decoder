//! The forecast of the end of a QSO through the Radar board (T50.5): a station that runs for several QSOs gets "a probable end in A-B s"
//! only after its earlier cycles, never when the setting is off, and the Radar rows are the same with the setting on or off.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_lang::exchange::ExchangeFormat;
use cw_lang::radar::RadarBoard;
use cw_sim::qsogen::Role;
use cw_sim::qsogen_v2;
use std::collections::BTreeMap;

/// Plays a session into a board, a tick every 0.5 s; returns the number of the grid points at which a forecast stood and the rows seen.
fn play(seed: u64, index: usize, on: bool) -> (u32, Vec<String>) {
    let s = qsogen_v2::generate(seed, index);
    let mut ev: Vec<(f64, u32, u8)> = Vec::new();
    let mut channels: BTreeMap<String, u32> = BTreeMap::new();
    for t in &s.transmissions {
        if !t.heard || t.sender.role == Role::Operator {
            continue;
        }
        let next = channels.len() as u32;
        let ch = *channels.entry(t.sender.call.clone()).or_insert(next);
        for &(tok, time) in &t.stamps {
            ev.push((time, ch, tok));
        }
    }
    ev.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut board = RadarBoard::new();
    board.configure(ExchangeFormat::RstZone, &s.own_call);
    board.set_forecast(on);
    let mut opened = BTreeMap::new();
    let (mut k, mut grid, mut stood) = (0usize, 0.5f64, 0u32);
    let mut rows = Vec::new();
    let end = ev.last().map_or(0.0, |e| e.0) + 40.0;
    while grid < end {
        while k < ev.len() && ev[k].0 < grid {
            let (time, ch, tok) = ev[k];
            if opened.insert(ch, ()).is_none() {
                board.on_opened(ch, 600.0 + 10.0 * f64::from(ch), time);
            }
            board.on_char(ch, &DecodedChar::new(tok, time, 0.9));
            k += 1;
        }
        board.tick(grid);
        let v = board.forecast_view(grid);
        for f in &v {
            assert!(f.from_s <= f.to_s && f.to_s >= 1, "{f:?}");
            assert!(f.cycles >= 3);
        }
        stood += u32::from(!v.is_empty());
        if ((grid * 2.0) as u64).is_multiple_of(10) {
            rows.push(serde_json::to_string(&board.rows(grid, true)).unwrap());
        }
        grid += 0.5;
    }
    (stood, rows)
}

#[test]
fn a_running_station_gets_a_forecast_after_its_cycles_and_the_rows_do_not_change() {
    let mut any = 0;
    for index in 0..48 {
        let (with, rows_with) = play(21, index, true);
        let (without, rows_without) = play(21, index, false);
        assert_eq!(
            without, 0,
            "the setting is off: no forecast (session {index})"
        );
        assert_eq!(
            rows_with, rows_without,
            "the rows are the same (session {index})"
        );
        any += with;
    }
    assert!(any > 0, "some run session of the 48 has a forecast");
}

#[test]
fn the_same_session_gives_the_same_forecasts() {
    for index in 0..16 {
        assert_eq!(play(22, index, true), play(22, index, true));
    }
}
