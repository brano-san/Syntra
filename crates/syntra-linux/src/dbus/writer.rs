use super::{Api, Iter, Message};
use crate::atspi::V;
use std::ffi::{c_int, c_void, CStr, CString};
use std::ptr::{from_ref, NonNull};

pub(crate) struct Writer<'a> {
    api: &'a Api,
    iter: &'a mut Iter,
}

struct Container<'a> {
    api: &'a Api,
    parent: &'a mut Iter,
    child: Iter,
    open: bool,
}

impl Drop for Container<'_> {
    fn drop(&mut self) {
        if self.open {
            // SAFETY: Both iterators belong to the same live D-Bus message and container.
            unsafe { (self.api.abandon_container)(self.parent, &mut self.child) };
        }
    }
}

impl<'a> Message<'a> {
    pub(crate) unsafe fn build(api: &'a Api, raw: *mut c_void, write: impl FnOnce(&mut Writer<'_>) -> Option<()>) -> Option<Self> {
        let msg = Self { api, raw: NonNull::new(raw)? };
        let mut iter = Iter::new();
        (api.iter_init_append)(raw, &mut iter);
        write(&mut Writer { api, iter: &mut iter })?;
        Some(msg)
    }

    pub(crate) unsafe fn encode(api: &'a Api, raw: *mut c_void, me: &str, values: &[V]) -> Option<Self> {
        Self::build(api, raw, |writer| values.iter().try_for_each(|v| writer.put(me, v)))
    }

    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.raw.as_ptr()
    }
}

enum Basic<'a> {
    Text(&'a CStr),
    Path(&'a CStr),
    Int(i32),
    Uint(u32),
    Short(i16),
    Bool(bool),
    Double(f64),
    Fd(i32),
}

impl Writer<'_> {
    fn container(&mut self, kind: u8, sig: Option<&str>, body: impl FnOnce(&mut Writer<'_>) -> Option<()>) -> Option<()> {
        let sig = sig.map(CString::new).transpose().ok()?;
        let signature = sig.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
        let mut guard = Container { api: self.api, parent: self.iter, child: Iter::new(), open: false };
        // SAFETY: Both iterators belong to the same live D-Bus message and container.
        if unsafe { (self.api.open_container)(guard.parent, kind as c_int, signature, &mut guard.child) } == 0 {
            return None;
        }
        guard.open = true;
        body(&mut Writer { api: self.api, iter: &mut guard.child })?;
        guard.open = false;
        // SAFETY: Both iterators belong to the same live D-Bus message and container.
        (unsafe { (self.api.close_container)(guard.parent, &mut guard.child) } != 0).then_some(())
    }

    fn basic(&mut self, value: Basic<'_>) -> Option<()> {
        let text;
        let flag;
        let (kind, ptr) = match &value {
            Basic::Text(s) | Basic::Path(s) => {
                text = s.as_ptr();
                (if matches!(value, Basic::Text(_)) { b's' } else { b'o' }, from_ref(&text).cast())
            }
            Basic::Bool(b) => {
                flag = u32::from(*b);
                (b'b', from_ref(&flag).cast())
            }
            Basic::Int(i) => (b'i', from_ref(i).cast()),
            Basic::Fd(fd) => (b'h', from_ref(fd).cast()),
            Basic::Uint(u) => (b'u', from_ref(u).cast()),
            Basic::Short(n) => (b'n', from_ref(n).cast()),
            Basic::Double(d) => (b'd', from_ref(d).cast()),
        };
        // SAFETY: The value storage matches the D-Bus type and lives through the append.
        (unsafe { (self.api.iter_append_basic)(self.iter, kind as c_int, ptr) } != 0).then_some(())
    }

    pub(super) fn text(&mut self, value: &CStr) -> Option<()> {
        self.basic(Basic::Text(value))
    }

    fn string(&mut self, value: &str) -> Option<()> {
        self.text(&CString::new(value.replace('\0', "")).ok()?)
    }

    fn path(&mut self, value: &str) -> Option<()> {
        self.basic(Basic::Path(&CString::new(value.replace('\0', "")).ok()?))
    }

    pub(crate) fn put(&mut self, me: &str, v: &V) -> Option<()> {
        match v {
            V::S(s) => self.string(s),
            V::I(i) => self.basic(Basic::Int(*i)),
            V::Fd(fd) => self.basic(Basic::Fd(*fd)),
            V::U(u) => self.basic(Basic::Uint(*u)),
            V::N(n) => self.basic(Basic::Short(*n)),
            V::B(b) => self.basic(Basic::Bool(*b)),
            V::D(d) => self.basic(Basic::Double(*d)),
            V::Ref(r) => self.container(b'r', None, |s| {
                s.string(r.bus(me))?;
                s.path(&r.path())
            }),
            V::Refs(rs) => self.container(b'a', Some("(so)"), |s| rs.iter().try_for_each(|r| s.put(me, &V::Ref(r.clone())))),
            V::Strs(v) => self.container(b'a', Some("s"), |s| v.iter().try_for_each(|x| s.string(x))),
            V::FileFilter(label, patterns) => self.container(b'a', Some("(sa(us))"), |filters| {
                filters.container(b'r', None, |filter| {
                    filter.string(label)?;
                    filter.container(b'a', Some("(us)"), |items| {
                        patterns.iter().try_for_each(|pattern| {
                            items.container(b'r', None, |entry| {
                                entry.basic(Basic::Uint(0))?;
                                entry.string(pattern)
                            })
                        })
                    })
                })
            }),
            V::Words(w) => self.container(b'a', Some("u"), |s| w.iter().try_for_each(|&x| s.basic(Basic::Uint(x)))),
            V::Dict(d) => self.container(b'a', Some("{ss}"), |s| {
                d.iter().try_for_each(|(k, x)| {
                    s.container(b'e', None, |e| {
                        e.string(k)?;
                        e.string(x)
                    })
                })
            }),
            V::Tuple(vs) => self.container(b'r', None, |s| vs.iter().try_for_each(|x| s.put(me, x))),
            V::Var(inner) => self.container(b'v', Some(&inner.sig()), |s| s.put(me, inner)),
            V::Actions(a) => self.container(b'a', Some("(sss)"), |s| a.iter().try_for_each(|(x, y, z)| s.container(b'r', None, |r| [x, y, z].iter().try_for_each(|w| r.string(w))))),
            V::Empty(item) => self.container(b'a', Some(item), |_| Some(())),
            V::Props(p) => self.container(b'a', Some("{sv}"), |s| {
                p.iter().try_for_each(|(k, x)| {
                    s.container(b'e', None, |e| {
                        e.string(k)?;
                        e.container(b'v', Some(&x.sig()), |v| v.put(me, x))
                    })
                })
            }),
        }
    }
}
