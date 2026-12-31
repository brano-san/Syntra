use super::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::System::{Ole::SafeArrayDestroy, Variant::VT_R8};
use windows_core::Ref;

fn array(item: Option<ITextRangeProvider>) -> Result<*mut SAFEARRAY> {
    // SAFETY: Each successful insertion retains the interface and the caller owns the returned array.
    unsafe {
        let sa = SafeArrayCreateVector(VT_UNKNOWN, 0, u32::from(item.is_some()));
        if sa.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        if let Some(item) = item {
            if let Err(error) = SafeArrayPutElement(sa, &0, item.as_raw()) {
                let _ = SafeArrayDestroy(sa);
                return Err(error);
            }
        }
        Ok(sa)
    }
}

fn invalid() -> Error {
    Error::from_hresult(E_INVALIDARG)
}

fn floor(value: &str, at: usize) -> usize {
    if at >= value.len() {
        return value.len();
    }
    value.grapheme_indices(true).take_while(|(i, _)| *i <= at).last().map_or(0, |(i, _)| i)
}

fn selection(n: &Node) -> Range<usize> {
    let value = n.value.as_deref().unwrap_or_default();
    let Some(s) = n.text_selection else { return value.len()..value.len() };
    let a = floor(value, s.anchor_byte);
    let b = floor(value, s.caret_byte);
    a.min(b)..a.max(b)
}

impl Element {
    fn range(&self, span: Range<usize>) -> ITextRangeProvider {
        TextRange { owner: Element { hub: self.hub.clone(), id: self.id }, span: Mutex::new(span) }.into()
    }
    fn edit<T>(&self, f: impl FnOnce(&Node) -> T) -> Result<T> {
        let view = self.hub.tree.lock().map_err(|_| Error::from_hresult(E_FAIL))?.clone();
        let node = view.node(self.id).filter(|n| n.role == Role::Edit).ok_or_else(gone)?;
        Ok(f(node))
    }
}

impl ITextProvider_Impl for Element_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        array(Some(self.range(self.edit(selection)?)))
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        let visible = self.edit(|n| match (n.text_carets.first(), n.text_carets.last()) {
            (Some((a, _)), Some((b, _))) => *a..*b,
            _ => 0..n.value.as_ref().map_or(0, String::len),
        })?;
        array(Some(self.range(visible)))
    }

    fn RangeFromChild(&self, _: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        Err(invalid())
    }

    fn RangeFromPoint(&self, point: &UiaPoint) -> Result<ITextRangeProvider> {
        let mut p = POINT { x: point.x as i32, y: point.y as i32 };
        // SAFETY: p is a writable local screen coordinate on the provider's window.
        unsafe { ScreenToClient(self.hwnd(), &mut p).ok()? };
        let at = self.edit(|n| {
            let distance = |r: &syntra_gfx::render::Rect| {
                let dy = (p.y as f32 - r.y - r.h * 0.5).abs();
                let dx = (p.x as f32 - r.x).abs();
                (dy as u32, dx as u32)
            };
            n.text_carets.iter().min_by_key(|(_, r)| distance(r)).map_or_else(|| selection(n).start, |(i, _)| *i)
        })?;
        Ok(self.range(at..at))
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        Ok(self.range(0..self.edit(|n| n.value.as_ref().map_or(0, String::len))?))
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        self.edit(|_| SupportedTextSelection_Single)
    }
}

#[implement(ITextRangeProvider)]
struct TextRange {
    owner: Element,
    span: Mutex<Range<usize>>,
}

fn endpoint(range: &Range<usize>, end: TextPatternRangeEndpoint) -> Result<usize> {
    match end {
        v if v == TextPatternRangeEndpoint_Start => Ok(range.start),
        v if v == TextPatternRangeEndpoint_End => Ok(range.end),
        _ => Err(invalid()),
    }
}

fn set_endpoint(range: &mut Range<usize>, end: TextPatternRangeEndpoint, at: usize) -> Result<()> {
    *range = match end {
        v if v == TextPatternRangeEndpoint_Start => at..range.end.max(at),
        v if v == TextPatternRangeEndpoint_End => range.start.min(at)..at,
        _ => return Err(invalid()),
    };
    Ok(())
}

fn boundaries(node: &Node, unit: TextUnit) -> Result<Vec<usize>> {
    let text = node.value.as_deref().unwrap_or_default();
    let mut breaks = vec![0];
    match unit {
        v if v == TextUnit_Character => breaks.extend(text.grapheme_indices(true).skip(1).map(|(i, _)| i)),
        v if v == TextUnit_Word => breaks.extend(text.split_word_bound_indices().filter(|(_, s)| !s.trim().is_empty()).map(|(i, _)| i)),
        v if v == TextUnit_Line || v == TextUnit_Paragraph => {
            breaks.extend(text.match_indices('\n').map(|(i, _)| i + 1));
            if unit == TextUnit_Line {
                breaks.extend(node.text_carets.windows(2).filter(|p| p[0].1.y != p[1].1.y).map(|p| p[1].0));
                breaks.sort_unstable();
            }
        }
        v if v == TextUnit_Format || v == TextUnit_Page || v == TextUnit_Document => {}
        _ => return Err(invalid()),
    }
    breaks.push(text.len());
    breaks.dedup();
    Ok(breaks)
}

fn empty_last_line(node: &Node, unit: TextUnit) -> bool {
    (unit == TextUnit_Line || unit == TextUnit_Paragraph) && node.value.as_deref().is_some_and(|text| text.ends_with('\n'))
}

fn shifted(index: usize, count: i32, max: usize) -> (usize, i32) {
    let to = index.saturating_add_signed(count as isize).min(max);
    (to, (to as i64 - index as i64) as i32)
}

impl TextRange {
    fn with<T>(&self, f: impl FnOnce(&Node, &mut Range<usize>) -> Result<T>) -> Result<T> {
        self.owner.edit(|node| {
            let text = node.value.as_deref().unwrap_or_default();
            let mut span = self.span.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
            span.start = floor(text, span.start);
            span.end = floor(text, span.end);
            f(node, &mut span)
        })?
    }

    fn current(&self) -> Result<Range<usize>> {
        self.with(|_, span| Ok(span.clone()))
    }

    fn other(&self, range: Ref<ITextRangeProvider>) -> Result<Range<usize>> {
        let other = range.ok()?.cast_object_ref::<TextRange>()?;
        if self.owner.id != other.owner.id || !Arc::ptr_eq(&self.owner.hub, &other.owner.hub) {
            return Err(invalid());
        }
        other.current()
    }
}

impl ITextRangeProvider_Impl for TextRange_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        Ok(self.owner.range(self.current()?))
    }

    fn Compare(&self, range: Ref<ITextRangeProvider>) -> Result<BOOL> {
        Ok((self.current()? == self.other(range)?).into())
    }

    fn CompareEndpoints(&self, end: TextPatternRangeEndpoint, target: Ref<ITextRangeProvider>, target_end: TextPatternRangeEndpoint) -> Result<i32> {
        let a = endpoint(&self.current()?, end)?;
        let b = endpoint(&self.other(target)?, target_end)?;
        Ok(a.cmp(&b) as i32)
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        self.with(|node, span| {
            let points = boundaries(node, unit)?;
            if points.last() == Some(&span.start) && (unit == TextUnit_Character || empty_last_line(node, unit)) {
                return Ok(());
            }
            let index = points.partition_point(|i| *i <= span.start).saturating_sub(1).min(points.len().saturating_sub(2));
            *span = points[index]..points.get(index + 1).copied().unwrap_or_default();
            Ok(())
        })
    }

    fn FindAttribute(&self, _: UIA_TEXTATTRIBUTE_ID, _: &VARIANT, _: BOOL) -> Result<ITextRangeProvider> {
        Err(Error::empty())
    }

    fn FindText(&self, text: &BSTR, backward: BOOL, ignorecase: BOOL) -> Result<ITextRangeProvider> {
        let mut needle = String::from_utf16(text).map_err(|_| invalid())?;
        if needle.is_empty() {
            return Err(invalid());
        }
        self.with(|node, span| {
            let original = &node.value.as_deref().unwrap_or_default()[span.clone()];
            let mut folded = String::new();
            let mut indices = Vec::new();
            let source = if ignorecase.as_bool() {
                needle = needle.to_lowercase();
                for (i, g) in original.grapheme_indices(true) {
                    indices.push((folded.len(), i));
                    folded.push_str(&g.to_lowercase());
                }
                indices.push((folded.len(), original.len()));
                &folded
            } else {
                original
            };
            let at = if backward.as_bool() { source.rfind(&needle) } else { source.find(&needle) }.ok_or_else(Error::empty)?;
            let position = |at| {
                let offset = if indices.is_empty() { at } else { indices[indices.binary_search_by_key(&at, |p| p.0).map_err(|_| Error::empty())?].1 };
                Ok::<_, Error>(span.start + offset)
            };
            Ok(self.owner.range(position(at)?..position(at + needle.len())?))
        })
    }

    fn GetAttributeValue(&self, attr: UIA_TEXTATTRIBUTE_ID) -> Result<VARIANT> {
        if attr == UIA_IsReadOnlyAttributeId {
            return self.owner.edit(|n| flag(!writable(n)));
        }
        // SAFETY: UIA returns a reference-counted sentinel for unsupported attributes.
        Ok(VARIANT::from(unsafe { UiaGetReservedNotSupportedValue()? }))
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        let mut origin = POINT::default();
        // SAFETY: The origin is a writable local client coordinate.
        unsafe { ClientToScreen(self.owner.hwnd(), &mut origin).ok()? };
        let values = self.with(|node, span| {
            let mut values = Vec::new();
            for row in node.text_carets.chunk_by(|a, b| a.1.y == b.1.y) {
                let mut selected = row.iter().filter(|(at, _)| (span.start..=span.end).contains(at)).map(|(_, r)| r);
                let Some(first) = selected.next() else { continue };
                let (left, right) = selected.fold((first.x, first.right()), |(left, right), r| (left.min(r.x), right.max(r.right())));
                values.extend([(origin.x as f32 + left) as f64, (origin.y as f32 + first.y) as f64, (right - left).max(1.) as f64, first.h as f64]);
            }
            Ok(values)
        })?;
        // SAFETY: The array copies the f64 values by index and ownership passes to UIA on success.
        unsafe {
            let sa = SafeArrayCreateVector(VT_R8, 0, values.len() as u32);
            if sa.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, value) in values.iter().enumerate() {
                if let Err(error) = SafeArrayPutElement(sa, &(i as i32), std::ptr::from_ref(value).cast()) {
                    let _ = SafeArrayDestroy(sa);
                    return Err(error);
                }
            }
            Ok(sa)
        }
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        self.owner.edit(|_| Element { hub: self.owner.hub.clone(), id: self.owner.id }.into())
    }

    fn GetText(&self, max: i32) -> Result<BSTR> {
        if max < -1 {
            return Err(invalid());
        }
        self.with(|node, span| {
            let text = &node.value.as_deref().unwrap_or_default()[span.clone()];
            let mut remaining = max as usize;
            let mut len = 0;
            for g in text.graphemes(true) {
                let Some(left) = remaining.checked_sub(g.encode_utf16().count()) else { break };
                len += g.len();
                remaining = left;
            }
            Ok(BSTR::from(&text[..len]))
        })
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        self.with(|node, span| {
            let points = boundaries(node, unit)?;
            if count == 0 || points.len() == 1 {
                return Ok(0);
            }
            let width = usize::from(span.start != span.end);
            let last = points.len() - 1;
            let max = if empty_last_line(node, unit) { last } else { last - width };
            let from = points.partition_point(|i| *i <= span.start).saturating_sub(1).min(max);
            let (to, moved) = shifted(from, count, max);
            if moved != 0 {
                *span = points[to]..points[(to + width).min(last)];
            }
            Ok(moved)
        })
    }

    fn MoveEndpointByUnit(&self, end: TextPatternRangeEndpoint, unit: TextUnit, count: i32) -> Result<i32> {
        self.with(|node, span| {
            let at = endpoint(span, end)?;
            let points = boundaries(node, unit)?;
            if count == 0 {
                return Ok(0);
            }
            let from = if count > 0 { points.partition_point(|i| *i <= at).saturating_sub(1) } else { points.partition_point(|i| *i < at) };
            let (to, moved) = shifted(from, count, points.len() - 1);
            set_endpoint(span, end, points[to])?;
            Ok(moved)
        })
    }

    fn MoveEndpointByRange(&self, end: TextPatternRangeEndpoint, target: Ref<ITextRangeProvider>, target_end: TextPatternRangeEndpoint) -> Result<()> {
        let at = endpoint(&self.other(target)?, target_end)?;
        self.with(|_, span| set_endpoint(span, end, at))
    }

    fn Select(&self) -> Result<()> {
        let Range { start, end } = self.current()?;
        self.owner.post(Event::A11ySelect { id: self.owner.id, start, end })
    }

    fn AddToSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32)))
    }

    fn ScrollIntoView(&self, align_top: BOOL) -> Result<()> {
        let span = self.current()?;
        let top = align_top.as_bool();
        self.owner.post(Event::A11yScrollText { id: self.owner.id, at: if top { span.start } else { span.end }, top })
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        array(None)
    }
}
