// Window docking and title-bar dragging.
use super::*;
#[derive(Clone, Copy, Debug)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
impl Rect {
    fn touches(self, b: Self) -> bool {
        let a = self;
        let overlap = |a: i32, w: i32, b: i32, h: i32| (a + w).min(b + h) - a.max(b) > 2;
        let near =
            |a: i32, w: i32, b: i32, h: i32| (a + w - b).abs() <= 2 || (b + h - a).abs() <= 2;
        near(a.x, a.w, b.x, b.w) && overlap(a.y, a.h, b.y, b.h)
            || near(a.y, a.h, b.y, b.h) && overlap(a.x, a.w, b.x, b.w)
    }
}
fn group(i: usize, rects: &[(usize, Rect)]) -> Vec<usize> {
    let mut members = vec![i];
    if i == 0 {
        let mut n = 0;
        while n < members.len() {
            if let Some((_, r)) = rects.iter().find(|(j, _)| *j == members[n]) {
                for &(j, b) in rects {
                    if !members.contains(&j) && r.touches(b) {
                        members.push(j);
                    }
                }
            }
            n += 1;
        }
    }
    members
}
fn snap(v: i32, candidates: &[i32]) -> i32 {
    candidates
        .iter()
        .find(|&&c| (v - c).abs() < 10)
        .copied()
        .unwrap_or(v)
}
pub struct Drag {
    origin: (i32, i32),
    members: Vec<(usize, Rect)>,
    xs: Vec<i32>,
    ys: Vec<i32>,
    top: i32,
}
impl App {
    fn rects(&self) -> Vec<(usize, Rect)> {
        self.windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.is_visible())
            .map(|(i, win)| {
                let (x, y) = win.position();
                let (w, h) = win.size();
                (i, Rect { x, y, w, h })
            })
            .collect()
    }
    pub fn begin_drag(&self, i: usize, e: &gtk::gdk::EventButton) {
        let (rx, ry) = e.root();
        let d = self.windows[i].display();
        if d.type_().name().contains("Wayland") {
            self.windows[i].begin_move_drag(1, rx as i32, ry as i32, e.time());
            return;
        }
        let rects = self.rects();
        let ids = group(i, &rects);
        let members: Vec<_> = rects
            .iter()
            .copied()
            .filter(|(j, _)| ids.contains(j))
            .collect();
        let Some(x) = members.iter().map(|(_, r)| r.x).min() else {
            return;
        };
        let y = members.iter().map(|(_, r)| r.y).min().unwrap();
        let w = members.iter().map(|(_, r)| r.x + r.w).max().unwrap() - x;
        let h = members.iter().map(|(_, r)| r.y + r.h).max().unwrap() - y;
        let (mut xs, mut ys, mut top) = (vec![], vec![], 0);
        for n in 0..d.n_monitors() {
            if let Some(m) = d.monitor(n) {
                let r = m.workarea();
                top = top.min(r.y());
                xs.extend([r.x(), r.x() + r.width() - w]);
                ys.extend([r.y(), r.y() + r.height() - h]);
            }
        }
        for (j, b) in rects {
            if !ids.contains(&j) {
                xs.extend([b.x, b.x + b.w, b.x - w, b.x + b.w - w]);
                ys.extend([b.y, b.y + b.h, b.y - h, b.y + b.h - h]);
            }
        }
        self.drag.replace(Some(Drag {
            origin: (rx as i32, ry as i32),
            members,
            xs: xs.iter().map(|v| v - x).collect(),
            ys: ys.iter().map(|v| v - y).collect(),
            top: top - y,
        }));
    }
    pub fn move_drag(&self, root: (f64, f64)) -> bool {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else { return false };
        let dx = snap(root.0 as i32 - d.origin.0, &d.xs);
        let dy = snap(root.1 as i32 - d.origin.1, &d.ys).max(d.top);
        for (i, r) in &d.members {
            self.windows[*i].move_(r.x + dx, r.y + dy);
        }
        true
    }
    pub fn snap_size(&self, i: usize, w: i32, h: i32) -> (i32, i32) {
        let (x, y) = self.windows[i].position();
        let mut xs = vec![];
        let mut ys = vec![];
        for (j, r) in self.rects() {
            if j != i {
                xs.extend([r.x, r.x + r.w]);
                ys.extend([r.y, r.y + r.h]);
            }
        }
        let d = self.windows[i].display();
        for n in 0..d.n_monitors() {
            if let Some(m) = d.monitor(n) {
                let r = m.workarea();
                xs.push(r.x() + r.width());
                ys.push(r.y() + r.height());
            }
        }
        (snap(x + w, &xs) - x, snap(y + h, &ys) - y)
    }
    pub fn shade(&self, i: usize) {
        let view = &self.views[i];
        let win = &self.windows[i];
        let width = view.width_request();
        let mut states = self.rolls.borrow_mut();
        let height = if let Some((height, widgets)) = states.remove(&i) {
            for w in widgets {
                w.show();
            }
            height
        } else {
            let fixed = if i == 6 {
                self.panels.borrow()[&6].fixed.clone()
            } else {
                win.child().unwrap().downcast::<gtk::Fixed>().unwrap()
            };
            let widgets: Vec<_> = fixed
                .children()
                .into_iter()
                .filter(|w| w != view && w.is_visible())
                .collect();
            for w in &widgets {
                w.hide();
            }
            states.insert(i, (view.height_request(), widgets));
            if i == 0 {
                width * 28 / 550
            } else {
                [28, 40, 30, 26, 28, 26, 26][i]
            }
        };
        if i == 0 {
            self.p.borrow_mut().shaded = states.contains_key(&0);
        }
        drop(states);
        view.set_size_request(width, height);
        win.resize(width, height);
        view.queue_draw();
        if matches!(i, 0 | 4) {
            self.apply_window_shapes();
        }
    }
}
#[test]
fn only_player_moves_connected_chain() {
    let rects = [
        (
            0,
            Rect {
                x: 0,
                y: 0,
                w: 100,
                h: 50,
            },
        ),
        (
            1,
            Rect {
                x: 102,
                y: 0,
                w: 90,
                h: 50,
            },
        ),
        (
            2,
            Rect {
                x: 192,
                y: 0,
                w: 60,
                h: 50,
            },
        ),
        (
            3,
            Rect {
                x: 252,
                y: 50,
                w: 50,
                h: 50,
            },
        ),
    ];
    assert_eq!(group(0, &rects), [0, 1, 2]);
    assert_eq!(group(1, &rects), [1]);
    assert_eq!(snap(91, &[100]), 100);
    assert_eq!(snap(90, &[100]), 90);
}
