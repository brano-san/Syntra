use windows::core::{implement, Interface, Result, BOOL, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::{CompositionEffectBrush, CompositionEffectSourceParameter, Compositor, Visual};
use windows::UI::Composition::Core::CompositorController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HWND};
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1GaussianBlur, D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION};
use windows::Win32::Graphics::Direct2D::Common::D2D1_BORDER_MODE_HARD;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, RoUninitialize, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT};
use windows_collections::IIterable;
use windows_future::AsyncStatus;
use windows_numerics::{Vector2, Vector3};
use windows::UI::Composition::{CompositionEffectFactory, ContainerVisual, SpriteVisual};
use syntra_gfx::render::Rect;

const BLUR_AMOUNT: &str = "Blur.BlurAmount";
const SOURCE: &str = "background";
const MAX_STANDARD_DEVIATION: f32 = 40.0;

struct RuntimeApartment(std::marker::PhantomData<std::rc::Rc<()>>);

impl Drop for RuntimeApartment {
    fn drop(&mut self) {
        // SAFETY: RoInitialize succeeded on the owning STA.
        unsafe { RoUninitialize() };
    }
}

struct Dispatcher(DispatcherQueueController);

impl Drop for Dispatcher {
    fn drop(&mut self) {
        let Ok(shutdown) = self.0.ShutdownQueueAsync() else { return };
        // SAFETY: Only the dispatcher's owning UI thread processes its own queue during shutdown.
        unsafe {
            let mut message = MSG::default();
            while matches!(shutdown.Status(), Ok(AsyncStatus::Started)) {
                if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    if message.message != WM_QUIT {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                } else {
                    let _ = MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
            }
        }
    }
}

pub(crate) struct BlurHost {
    compositor: Compositor,
    controller: CompositorController,
    _dispatcher: Option<Dispatcher>,
    _apartment: RuntimeApartment,
}

impl BlurHost {
    pub(crate) fn new() -> Result<Self> {
        // SAFETY: Syntra initializes OLE on this STA before creating its compositor.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        let apartment = RuntimeApartment(std::marker::PhantomData);
        let dispatcher = if DispatcherQueue::GetForCurrentThread().is_ok() {
            None
        } else {
            let options = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
            // SAFETY: A queue is created only for this thread, and the options match the current STA.
            Some(Dispatcher(unsafe { CreateDispatcherQueueController(options)? }))
        };
        let controller = CompositorController::new()?;
        let compositor = controller.Compositor()?;
        Ok(Self { compositor, controller, _dispatcher: dispatcher, _apartment: apartment })
    }
}

struct Region {
    sprite: SpriteVisual,
    brush: CompositionEffectBrush,
    bounds: Rect,
    strength: u8,
}

pub(super) struct BackgroundBlur {
    target: DesktopWindowTarget,
    layer: ContainerVisual,
    factory: CompositionEffectFactory,
    regions: Vec<Region>,
    _host_backdrop: HostBackdrop,
    host: BlurHost,
}

impl BackgroundBlur {
    fn new(hwnd: HWND) -> Result<Self> {
        let host = BlurHost::new()?;
        set_host_backdrop(hwnd, true)?;
        let backdrop = HostBackdrop(hwnd);
        let compositor = &host.compositor;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // SAFETY: The HWND outlives the bottom composition target. Syntra draws its content on the top target.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false) }?;
        let source = CompositionEffectSourceParameter::Create(&HSTRING::from(SOURCE))?;
        let effect: IGraphicsEffect = GaussianBlur { source }.into();
        let properties = IIterable::<HSTRING>::from(vec![HSTRING::from(BLUR_AMOUNT)]);
        let factory = compositor.CreateEffectFactoryWithProperties(&effect, &properties)?;
        let layer = compositor.CreateContainerVisual()?;
        target.SetRoot(&layer)?;
        Ok(Self { target, layer, factory, regions: Vec::new(), _host_backdrop: backdrop, host })
    }

    pub(super) fn update(slot: &mut Option<Self>, hwnd: HWND, regions: &[(Rect, u8)]) -> Result<()> {
        if regions.is_empty() {
            *slot = None;
            return Ok(());
        }
        let this = match slot {
            Some(active) => active,
            None => slot.insert(Self::new(hwnd)?),
        };
        if this.regions.len() == regions.len() && this.regions.iter().zip(regions).all(|(stored, &(bounds, strength))| stored.bounds == bounds && stored.strength == strength) {
            return Ok(());
        }
        let visuals = this.layer.Children()?;
        while this.regions.len() > regions.len() {
            if let Some(region) = this.regions.pop() {
                visuals.Remove(&region.sprite)?;
            }
        }
        for (index, &(bounds, strength)) in regions.iter().enumerate() {
            if index == this.regions.len() {
                let compositor = &this.host.compositor;
                let brush = this.factory.CreateBrush()?;
                brush.SetSourceParameter(&HSTRING::from(SOURCE), &compositor.CreateHostBackdropBrush()?)?;
                let sprite = compositor.CreateSpriteVisual()?;
                sprite.SetBrush(&brush)?;
                visuals.InsertAtTop(&sprite)?;
                this.regions.push(Region { sprite, brush, bounds: Rect::default(), strength: 0 });
            }
            let region = &mut this.regions[index];
            if region.bounds != bounds {
                region.sprite.SetSize(Vector2 { x: bounds.w, y: bounds.h })?;
                region.sprite.SetOffset(Vector3 { x: bounds.x, y: bounds.y, z: 0. })?;
                region.bounds = bounds;
            }
            if region.strength != strength {
                region.brush.Properties()?.InsertScalar(&HSTRING::from(BLUR_AMOUNT), f32::from(strength.min(100)) * MAX_STANDARD_DEVIATION / 100.)?;
                region.strength = strength;
            }
        }
        this.host.controller.Commit()
    }
}

impl Drop for BackgroundBlur {
    fn drop(&mut self) {
        let _ = self.target.SetRoot(None::<&Visual>);
        let _ = self.host.controller.Commit();
    }
}

struct HostBackdrop(HWND);

pub(super) fn supported(hwnd: HWND) -> bool {
    set_host_backdrop(hwnd, false).is_ok()
}

impl Drop for HostBackdrop {
    fn drop(&mut self) {
        let _ = set_host_backdrop(self.0, false);
    }
}

fn set_host_backdrop(hwnd: HWND, enabled: bool) -> Result<()> {
    let enabled = BOOL::from(enabled);
    // SAFETY: The window is alive and the attribute accepts a BOOL of the given length.
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &enabled as *const BOOL as _, size_of::<BOOL>() as u32) }
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct GaussianBlur {
    source: CompositionEffectSourceParameter,
}

impl IGraphicsEffectSource_Impl for GaussianBlur_Impl {}

impl IGraphicsEffect_Impl for GaussianBlur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::from("Blur"))
    }

    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for GaussianBlur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(&self, name: &PCWSTR, index: *mut u32, mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        if name.is_null() || index.is_null() || mapping.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: The composition API passes a valid NUL-terminated property name.
        let name = unsafe { name.to_string() }.map_err(|_| E_INVALIDARG)?;
        if name != "BlurAmount" {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: D2D supplies writable output slots, checked for null above.
        unsafe {
            index.write(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32);
            mapping.write(GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT);
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index as i32 {
            index if index == D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 => PropertyValue::CreateSingle(0.0),
            index if index == D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32),
            index if index == D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32),
            _ => return Err(E_INVALIDARG.into()),
        }?
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            self.source.cast()
        } else {
            Err(E_INVALIDARG.into())
        }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}
