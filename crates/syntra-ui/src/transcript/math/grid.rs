use super::*;

impl<B: TextBackend> Parser<'_, '_, '_, B> {
    pub(super) fn array(&mut self, em: f32, depth: usize) -> Option<Boxed> {
        let (kind, body) = self.input.trim_start().strip_prefix('{')?.split_once('}')?;
        if !matches!(kind, "matrix" | "bmatrix" | "pmatrix" | "aligned" | "cases") {
            return None;
        }
        let (cells, end) = body.split_once("\\end{")?;
        let (close, rest) = end.split_once('}')?;
        if kind != close || cells.contains("\\begin") {
            return None;
        }
        let mut rows = Vec::new();
        let cells = cells.trim_end();
        for line in cells.strip_suffix("\\\\").unwrap_or(cells).split("\\\\") {
            if rows.len() >= 6 {
                return None;
            }
            let mut row = Vec::new();
            for value in line.split('&') {
                if row.len() >= 6 {
                    return None;
                }
                self.input = value;
                row.push(self.row(em, depth + 1, None)?);
            }
            rows.push(row);
        }
        self.input = rest;
        arrange(rows, kind, em)
    }
}

pub(super) fn arrange(rows: Vec<Vec<Boxed>>, kind: &str, em: f32) -> Option<Boxed> {
    let columns = rows.first()?.len();
    if matches!(kind, "aligned" | "cases") && columns != 2 {
        return None;
    }
    let mut widths = vec![0f32; columns];
    let mut heights = Vec::with_capacity(rows.len());
    for row in &rows {
        if row.len() != columns || row.iter().any(|cell| cell.marks.is_empty()) {
            return None;
        }
        let mut ascent = 0f32;
        let mut descent = 0f32;
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = width.max(cell.width);
            ascent = ascent.max(cell.ascent);
            descent = descent.max(cell.descent);
        }
        heights.push((ascent, descent));
    }
    let delimiters = match kind {
        "pmatrix" => (Some('('), Some(')')),
        "bmatrix" => (Some('['), Some(']')),
        "cases" => (Some('{'), None),
        _ => (None, None),
    };
    let gap = em * 0.23;
    let height = heights.iter().map(|(up, down)| up + down + gap).sum::<f32>();
    let top = -em * 0.25 - height * 0.5;
    let mut out = Boxed::default();
    let mut y = top + gap * 0.5;
    let stroke = (em * 0.063).max(1.);
    let delimiter = |sign, x| Mark { x, y: top, shape: Shape::Sign(sign, em * 0.33, height, stroke) };
    let mut start = 0.;
    if let Some(sign) = delimiters.0 {
        out.marks.push(delimiter(sign, em * 0.07));
        start = em * 0.65;
    }
    for (row, (ascent, descent)) in rows.into_iter().zip(heights) {
        y += ascent;
        let mut x = start;
        for (i, (cell, width)) in row.into_iter().zip(&widths).enumerate() {
            let space = width - cell.width;
            let offset = match kind {
                "aligned" if i == 0 => space,
                "cases" | "aligned" => 0.,
                _ => space * 0.5,
            };
            out.insert(cell, x + offset, y);
            x += width + if kind == "aligned" { 0. } else { em * 0.84 };
        }
        y += descent + gap;
    }
    if let Some(sign) = delimiters.1 {
        out.marks.push(delimiter(sign, out.width + em * 0.25));
        out.width += em * 0.65;
    }
    out.ascent = -top + stroke;
    out.descent = top + height + stroke;
    Some(out)
}
