//! Where everything is on the pages for an online room, for those who draw it and for the mouse.

use super::char_select::CharSelectScene;
use super::net_lobby::{
    NetLobbyScene, NetLobbyState, RoomItem, RoomRow, RoomView, MAX_RECENT_SERVERS, ROOM_CODE_LEN,
};
use crate::room_label::room_text_width;
use lf2_render::Rect;

/// How far the page of the character selection is moved up in a room, for the rules below it.
pub(crate) const ROOM_PAGE_UP: i32 = 31;
/// Left and right edge of what is drawn below that page.
pub(crate) const ROOM_LEFT: i32 = 40;
pub(crate) const ROOM_RIGHT: i32 = 745;

/// Where the picture of a seat is in a room. Its three lines are below it.
pub(crate) fn room_seat_pos(seat: usize) -> (i32, i32) {
    let (x, y) = CharSelectScene::card_pos(seat);
    (x, y - ROOM_PAGE_UP)
}

/// One of the three lines of a seat: the name, the fighter or the team. All 16 characters of a
/// name fit into it.
pub(crate) fn room_seat_line(seat: usize, line: i32) -> Rect {
    let (x, y) = room_seat_pos(seat);
    Rect::new(x - 4, y + 124 + 22 * line, 128, 18)
}

/// How many rows fit into a column below the page of a room.
pub(crate) const ROOM_LINES: usize = 4;
/// Left edge and width of these columns.
const ROOM_COLUMNS: [(i32, i32); 3] = [(ROOM_LEFT, 170), (216, 296), (518, 227)];

/// The place of a row in one of the columns below the page of a room.
pub(crate) fn room_line(column: usize, line: usize) -> Rect {
    let (x, w) = ROOM_COLUMNS[column];
    Rect::new(x, 483 + 13 * line as i32, w, 14)
}

/// The rows of a room below the seats, each with its place: what the player does and the number of
/// computers on the left, and the rules next to it in as many columns as they need. Seven of them
/// leave the last place free, for what there is to say about the row to the left of it. The rows for
/// the own seat are left out.
pub(crate) fn room_rule_areas(rows: &[RoomRow]) -> impl Iterator<Item = (&RoomRow, Rect)> {
    let (mut actions, mut rules) = (0, 0);
    rows.iter().filter_map(move |row| {
        let (first, line) = match row.item {
            RoomItem::Fighter | RoomItem::Team => return None,
            RoomItem::Ready | RoomItem::Start | RoomItem::Leave | RoomItem::Computers => {
                (0, &mut actions)
            }
            RoomItem::Fetch | RoomItem::Cancel => (0, &mut actions),
            _ => (1, &mut rules),
        };
        // The first four rules are the long ones, such as the name of the map.
        let column = first + *line / ROOM_LINES;
        let area = (column < ROOM_COLUMNS.len()).then(|| room_line(column, *line % ROOM_LINES))?;
        *line += 1;
        Some((row, area))
    })
}

/// How far beside a line of a room one can still point to it.
const LINE_MARGIN: i32 = 5;

impl RoomView {
    /// The row that is at this place of the picture, if the player can do something with it, and the
    /// way to its next value there: `-1` on the arrow to the left, otherwise `1`.
    pub(crate) fn row_at(&self, x: i32, y: i32) -> Option<(&RoomRow, i32)> {
        let own = self.seats.iter().position(|seat| seat.is_mine);
        let own = self.rows.iter().filter_map(|row| {
            let seat = own?;
            let line = |line| room_seat_line(seat, line);
            let area = match row.item {
                // With the picture and the name above it.
                RoomItem::Fighter => {
                    let (top, last) = (room_seat_pos(seat).1, line(1));
                    Rect::new(last.x, top, last.w, last.y + last.h - top)
                }
                RoomItem::Team => line(2),
                _ => return None,
            };
            // The arrows are at both ends.
            Some((row, area, area.x..area.x + area.w / 2))
        });
        let rules = room_rule_areas(&self.rows).map(|(row, area)| {
            let arrow = area.x + 8 + room_text_width(&row.label) + 2 * 8;
            let middle = arrow + 2 * 8 + room_text_width(&row.value) / 2;
            (row, area, arrow - 8..middle)
        });
        let beside = |area: &Rect| (area.y - y).max(y - (area.y + area.h - 1)).max(0);
        // Not the next one to a row that cannot be changed.
        let near = own.chain(rules).filter(|(_, area, _)| {
            (area.x..area.x + area.w).contains(&x) && beside(area) <= LINE_MARGIN
        });
        let (row, _, before) = near.min_by_key(|(_, area, _)| beside(area))?;
        let step = if before.contains(&x) { -1 } else { 1 };
        (!row.locked).then_some((row, step))
    }
}

/// The left edge of everything on the pages where something is typed, and its width.
pub(crate) const INPUT_LEFT: i32 = 220;
pub(crate) const INPUT_WIDTH: i32 = 354;
/// How many recent addresses fit below an input box.
const RECENT_LINES: usize = 4;
/// How far the page with the keys for the number of a room is moved up, for the keys below it.
const CODE_PAGE_UP: i32 = 60;

/// Something to click on a page where something is typed, or where the player waits for others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputSpot {
    Digit(u8),
    Delete,
    /// Whether to use direct ways.
    Direct,
    /// The address that is there in the list of the recent ones.
    Recent(usize),
    Back,
    Enter,
}

impl NetLobbyScene {
    /// The panel in the middle of the page.
    pub(crate) fn panel(&self) -> Rect {
        let (top, bottom) = match self.state {
            NetLobbyState::RoomCodeInput => (90 - CODE_PAGE_UP, 544),
            _ if self.takes_text() => (90, 490),
            _ => (90, 430),
        };
        Rect::new(170, top, 454, bottom - top)
    }

    /// Whether the player waits for somebody, and can only give up.
    pub(crate) fn is_waiting(&self) -> bool {
        matches!(
            self.state,
            NetLobbyState::HostWaiting
                | NetLobbyState::ClientConnecting
                | NetLobbyState::RoomConnecting
        )
    }

    /// What can be clicked on a page where something is typed, or where the player waits.
    pub(crate) fn input_spots(&self) -> Vec<(InputSpot, Rect)> {
        const GAP: i32 = 6;
        if self.is_waiting() {
            let area = Rect::new(INPUT_LEFT, 340, INPUT_WIDTH, 58);
            return vec![(InputSpot::Back, area)];
        }
        if !self.takes_text() {
            return Vec::new();
        }
        let (left, width) = (INPUT_LEFT, INPUT_WIDTH);
        let half = (width - GAP) / 2;
        let both = |y, h| {
            [
                (InputSpot::Back, Rect::new(left, y, half, h)),
                (InputSpot::Enter, Rect::new(left + half + GAP, y, half, h)),
            ]
        };
        if self.state == NetLobbyState::RoomCodeInput {
            const KEY: (i32, i32) = (54, 58);
            let (across, down) = (KEY.0 + GAP, KEY.1 + GAP);
            let top = 410 - CODE_PAGE_UP;
            let digits = (0..10).map(|at| {
                let (x, y) = (left + at % 5 * across, top + at / 5 * down);
                let digit = (at as u8 + 1) % 10;
                (InputSpot::Digit(digit), Rect::new(x, y, KEY.0, KEY.1))
            });
            let delete = Rect::new(left + 5 * across, top, KEY.0, down + KEY.1);
            let direct = Rect::new(left, 342 - CODE_PAGE_UP, width, 60);
            let others = [(InputSpot::Delete, delete), (InputSpot::Direct, direct)];
            return digits
                .chain(others)
                .chain(both(top + 2 * down, KEY.1))
                .collect();
        }
        self.recent_lines().chain(both(436, 44)).collect()
    }

    /// The recent addresses that fit on the page. The one in the input box stays in sight when the
    /// list is longer than the room for it.
    fn recent_lines(&self) -> impl Iterator<Item = (InputSpot, Rect)> {
        let count = self.recent_servers().len().min(MAX_RECENT_SERVERS);
        let first = (self.recent_at).map_or(0, |at| at.saturating_sub(RECENT_LINES - 1));
        (first..count)
            .take(RECENT_LINES)
            .enumerate()
            .map(|(line, at)| {
                let y = 354 + 16 * line as i32;
                (
                    InputSpot::Recent(at),
                    Rect::new(INPUT_LEFT, y, INPUT_WIDTH, 16),
                )
            })
    }

    /// What of that is at this place of the picture.
    pub(crate) fn input_spot_at(&self, (x, y): (i32, i32)) -> Option<InputSpot> {
        let spots = self.input_spots();
        let found = spots.into_iter().find(|(_, area)| area.contains(x, y));
        found.map(|(spot, _)| spot)
    }

    /// Whether there is enough in the input box to go on.
    pub(crate) fn can_enter(&self) -> bool {
        match self.state {
            NetLobbyState::RoomServerInput => !self.room_server.trim().is_empty(),
            NetLobbyState::ClientIpInput => !self.ip_input.text.trim().is_empty(),
            NetLobbyState::RoomCodeInput => matches!(self.room_code.len(), 0 | ROOM_CODE_LEN),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::net_lobby::RoomSeat;
    use lf2_core::{WINDOW_HEIGHT, WINDOW_WIDTH};

    fn room(locked: &[RoomItem]) -> RoomView {
        let row = |item, label: &str, value: &str, adjustable| RoomRow {
            item,
            label: label.into(),
            value: value.into(),
            adjustable,
            locked: locked.contains(&item),
        };
        let seat = |is_mine| RoomSeat {
            is_mine,
            ..RoomSeat::default()
        };
        RoomView {
            seats: vec![seat(false), seat(true)],
            rows: vec![
                row(RoomItem::Fighter, "Fighter", "Davis", true),
                row(RoomItem::Team, "Team", "Red", true),
                row(RoomItem::Ready, "Ready", "No", false),
                row(RoomItem::Leave, "Leave the room", "", false),
                row(RoomItem::Mode, "Mode", "Versus", true),
                row(RoomItem::Map, "Map", "HK Coliseum", true),
                row(RoomItem::Sync, "Sync (同步方式)", "Rollback (回滾)", true),
            ],
            ..RoomView::default()
        }
    }

    fn at(room: &RoomView, x: i32, y: i32) -> Option<(RoomItem, i32)> {
        room.row_at(x, y).map(|(row, step)| (row.item, step))
    }

    #[test]
    fn a_place_in_a_room_belongs_to_the_nearest_row() {
        let room = room(&[]);
        let (left, top) = room_seat_pos(1);
        for (y, item) in [
            (0, RoomItem::Fighter),
            (150, RoomItem::Fighter),
            (172, RoomItem::Team),
        ] {
            assert_eq!(at(&room, left + 20, top + y), Some((item, -1)));
            assert_eq!(at(&room, left + 100, top + y), Some((item, 1)));
        }
        let (other, _) = room_seat_pos(0);
        assert_eq!(at(&room, other + 20, top + 50), None, "somebody else");

        for (row, area) in room_rule_areas(&room.rows) {
            let middle = area.y + area.h / 2;
            assert_eq!(at(&room, area.x + 1, middle), Some((row.item, 1)));
            if row.adjustable {
                // The arrows are before and behind the value.
                let arrow = area.x + 8 + room_text_width(&format!("{}: ", row.label));
                let value = room_text_width(&format!("< {} ", row.value));
                assert_eq!(at(&room, arrow + 4, middle), Some((row.item, -1)));
                assert_eq!(at(&room, arrow + value + 4, middle), Some((row.item, 1)));
            }
        }
        // A bit too high, and much too high.
        let mode = room_line(1, 0);
        assert_eq!(at(&room, mode.x + 1, mode.y - 4), Some((RoomItem::Mode, 1)));
        assert_eq!(at(&room, mode.x + 1, mode.y - 8), None);
        assert_eq!(at(&room, -1, -1), None, "no mouse");
    }

    #[test]
    fn nothing_happens_on_a_row_that_is_locked() {
        let room = room(&[RoomItem::Mode]);
        let mode = room_line(1, 0);
        for y in mode.y - 4..mode.y + 12 {
            assert_eq!(at(&room, mode.x + 1, y), None);
        }
        assert_eq!(at(&room, mode.x + 1, mode.y + 20), Some((RoomItem::Map, 1)));
        assert_eq!(at(&RoomView::default(), mode.x + 1, mode.y), None);
    }

    #[test]
    fn everything_to_click_has_its_own_place_in_the_panel() {
        let mut lobby = NetLobbyScene::new();
        let address = |at: usize| format!("10.0.0.{at}");
        lobby.recent.rooms = (0..MAX_RECENT_SERVERS).map(address).collect();
        for state in [
            NetLobbyState::RoomServerInput,
            NetLobbyState::ClientIpInput,
            NetLobbyState::RoomCodeInput,
        ] {
            lobby.state = state;
            lobby.ip_input.active = true;
            let (panel, spots) = (lobby.panel(), lobby.input_spots());
            assert!(panel.y >= 0 && panel.y + panel.h <= WINDOW_HEIGHT);
            assert!(panel.x >= 0 && panel.x + panel.w <= WINDOW_WIDTH);
            for (i, (spot, a)) in spots.iter().enumerate() {
                let corner = (a.x + a.w - 1, a.y + a.h - 1);
                assert!(panel.contains(a.x, a.y) && panel.contains(corner.0, corner.1));
                assert_eq!(lobby.input_spot_at((a.x, a.y)), Some(*spot));
                for (other, b) in &spots[..i] {
                    let apart = a.x + a.w <= b.x
                        || b.x + b.w <= a.x
                        || a.y + a.h <= b.y
                        || b.y + b.h <= a.y;
                    assert!(apart, "{spot:?} and {other:?}");
                }
            }
            for spot in [InputSpot::Back, InputSpot::Enter] {
                assert!(spots.iter().any(|(other, _)| *other == spot));
            }
        }
        for state in [
            NetLobbyState::HostWaiting,
            NetLobbyState::ClientConnecting,
            NetLobbyState::RoomConnecting,
        ] {
            lobby.state = state;
            let (panel, spots) = (lobby.panel(), lobby.input_spots());
            let [(InputSpot::Back, a)] = spots[..] else {
                panic!("{state:?}: {spots:?}");
            };
            assert!(panel.contains(a.x, a.y) && panel.contains(a.x + a.w - 1, a.y + a.h - 1));
        }
        lobby.state = NetLobbyState::Room;
        assert_eq!(lobby.input_spots(), []);
    }

    #[test]
    fn the_address_in_the_input_box_stays_in_sight() {
        let mut lobby = NetLobbyScene::new();
        lobby.state = NetLobbyState::RoomServerInput;
        let shown = |lobby: &NetLobbyScene| -> Vec<usize> {
            let recent = lobby.recent_lines().filter_map(|(spot, _)| match spot {
                InputSpot::Recent(at) => Some(at),
                _ => None,
            });
            recent.collect()
        };
        assert!(shown(&lobby).is_empty());
        lobby.recent.rooms = vec!["a".into(), "b".into()];
        assert_eq!(shown(&lobby), [0, 1]);
        lobby.recent.rooms = ["a", "b", "c", "d", "e", "f"].map(String::from).to_vec();
        lobby.recent_at = Some(5);
        assert_eq!(shown(&lobby), [2, 3, 4, 5]);
    }
}
