//! Tabulky.

use ego_tree::NodeRef;
use ratatui::style::{Color, Modifier, Style};
use scraper::Node;

use super::out::{Out, push_str};
use super::{Ctx, Frame, Line, Picture, Renderer, Span, UNBOUNDED, line_width};
use crate::page::{attr, tag};

struct Cell<'a> {
    node: NodeRef<'a, Node>,
    col: usize,
    span: usize,
}

impl<'a> Renderer<'a> {
    /// Vykreslí buňku samostatně do dané šířky.
    fn cell(&mut self, node: NodeRef<'a, Node>, width: usize, ctx: Ctx) -> Out {
        let outer = std::mem::replace(&mut self.out, Out::new(width));
        let lists = std::mem::take(&mut self.lists);
        let bold = ctx.style.add_modifier(Modifier::BOLD);
        let style = if tag(node) == "th" { bold } else { ctx.style };
        if let Some(id) = attr(node, "id") {
            self.out.anchor(id);
        }
        self.children(node, Ctx { style, ..ctx });
        self.out.flush();
        self.lists = lists;
        std::mem::replace(&mut self.out, outer)
    }

    pub(super) fn table(&mut self, table: NodeRef<'a, Node>, ctx: Ctx) {
        self.out.margin();
        let mut row_nodes = Vec::new();
        for n in table.children() {
            match tag(n) {
                "tr" => row_nodes.push(n),
                "thead" | "tbody" | "tfoot" => row_nodes.extend(n.children().filter(|r| tag(*r) == "tr")),
                "caption" => self.walk(n, ctx),
                _ => {}
            }
        }
        let (rows, cols) = grid(&row_nodes);
        let nested = table.descendants().skip(1).any(|n| tag(n) == "table");
        let header = rows.first().is_some_and(|r| !r.is_empty() && r.iter().all(|c| tag(c.node) == "th"));
        let gap = if header { 3 } else { 2 };
        let gaps = gap * cols.saturating_sub(1);
        let framed = header && !nested && cols > 1 && self.can_frame() && self.out.avail() >= 4 + gaps + cols * 5;
        let room = self.out.avail().saturating_sub(gaps + if framed { 4 } else { 0 });

        // Tabulky použité k rozvržení stránky a příliš těsné tabulky vypíšeme pod sebe.
        if nested || cols < 2 || room < cols * 5 {
            for (tr, row) in row_nodes.iter().zip(&rows) {
                if let Some(id) = attr(*tr, "id") {
                    self.out.anchor(id);
                }
                for c in row {
                    let style = if tag(c.node) == "th" { ctx.style.add_modifier(Modifier::BOLD) } else { ctx.style };
                    self.out.flush();
                    self.children(c.node, Ctx { style, ..ctx });
                    self.out.flush();
                }
            }
            return self.out.margin();
        }

        let mut natural = vec![0; cols];
        for c in rows.iter().flatten().filter(|c| c.span == 1) {
            let items = self.items.len();
            let measured = self.cell(c.node, UNBOUNDED, ctx);
            self.items.truncate(items);
            let w = measured.lines.iter().map(line_width).max().unwrap_or(0);
            natural[c.col] = natural[c.col].max(w);
        }
        let widths = distribute(&natural, room);
        let outer = framed.then(|| self.open_frame());
        let mut frame = Frame::default();

        for (y, (tr, row)) in row_nodes.iter().zip(&rows).enumerate() {
            if let Some(id) = attr(*tr, "id") {
                self.out.anchor(id);
            }
            let mut rendered = Vec::new();
            for c in row {
                let w = widths[c.col..c.col + c.span].iter().sum::<usize>() + gap * (c.span - 1);
                rendered.push((c.col, w, self.cell(c.node, w.max(1), ctx)));
            }
            let base = self.out.lines.len() + (self.out.blank.is_some() && !self.out.lines.is_empty()) as usize;
            for (_, _, cell) in &mut rendered {
                self.out.anchors.extend(cell.anchors.drain(..).map(|(n, l)| (n, l + base)));
            }
            let indent = self.out.width - self.out.avail().min(self.out.width);
            for (col, _, cell) in &mut rendered {
                let left = indent + widths[..*col].iter().sum::<usize>() + gap * *col;
                let moved = cell.pictures.drain(..).map(|p| Picture { line: p.line + base, col: p.col + left, ..p });
                self.out.pictures.extend(moved);
            }
            let height = rendered.iter().map(|(_, _, c)| c.lines.len()).max().unwrap_or(0);
            let dim = Style::new().fg(Color::DarkGray);
            for i in 0..height {
                let mut line = Line::new();
                let mut x = 0;
                for (col, w, cell) in &rendered {
                    let start = widths[..*col].iter().sum::<usize>() + gap * col;
                    let padding = start.saturating_sub(x);
                    if header && *col > 0 && padding >= gap {
                        push_str(&mut line, &" ".repeat(padding - 2), Style::default(), None);
                        push_str(&mut line, "│ ", dim, None);
                    } else {
                        push_str(&mut line, &" ".repeat(padding), Style::default(), None);
                    }
                    x = x.max(start);
                    if let Some(content) = cell.lines.get(i) {
                        x += line_width(content).min(*w);
                        line.extend(content.iter().cloned());
                    }
                }
                self.out.push_line(line);
            }
            if header && y == 0 && (!framed || rows.len() > 1) {
                frame.rule = Some(self.out.lines.len());
                let rule = widths.iter().map(|w| "─".repeat(*w)).collect::<Vec<_>>().join("─┼─");
                self.out.push_line(vec![Span { text: rule, style: dim, item: None }]);
            }
        }
        if let Some(outer) = outer {
            let ticks = |row: Option<&Vec<Cell>>| -> Vec<usize> {
                let starts = row.into_iter().flatten().filter(|c| c.col > 0);
                starts.map(|c| widths[..c.col].iter().sum::<usize>() + gap * c.col - 2).collect()
            };
            frame.top = ticks(rows.first());
            frame.bottom = ticks(rows.last());
            self.close_frame(outer, frame);
        }
        self.out.margin();
    }
}

/// Rozmístí buňky do sloupců s ohledem na colspan a rowspan.
fn grid<'a>(rows: &[NodeRef<'a, Node>]) -> (Vec<Vec<Cell<'a>>>, usize) {
    let mut occupied: Vec<usize> = Vec::new();
    let mut cols = 0;
    let mut out = Vec::new();
    for tr in rows {
        let mut col = 0;
        let mut row = Vec::new();
        let mut next = vec![0; occupied.len()];
        for (i, left) in occupied.iter().enumerate() {
            next[i] = left.saturating_sub(1);
        }
        for node in tr.children().filter(|n| matches!(tag(*n), "td" | "th")) {
            let number = |name, max| attr(node, name).and_then(|s| s.trim().parse().ok()).unwrap_or(1usize).clamp(1, max);
            let (span, down) = (number("colspan", 50), number("rowspan", 1000));
            while occupied.get(col).is_some_and(|left| *left > 0) {
                col += 1;
            }
            if next.len() < col + span {
                next.resize(col + span, 0);
            }
            next[col..col + span].iter_mut().for_each(|n| *n = (*n).max(down - 1));
            row.push(Cell { node, col, span });
            col += span;
            cols = cols.max(col);
        }
        occupied = next;
        out.push(row);
    }
    (out, cols)
}

/// Úzké sloupce dostanou, co potřebují, zbytek se rozdělí mezi široké.
fn distribute(natural: &[usize], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&i| natural[i]);
    let mut widths = vec![0; natural.len()];
    let mut left = room;
    for (done, &i) in order.iter().enumerate() {
        widths[i] = natural[i].min(left / (natural.len() - done));
        left -= widths[i];
    }
    widths
}
