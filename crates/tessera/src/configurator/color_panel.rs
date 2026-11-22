use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{NSColor, NSColorPanel, NSColorSpace};
use objc2_foundation::NSObject;

type Changes = UnboundedSender<[u8; 3]>;

define_class!(
    // SAFETY: NSObject allows subclasses and the target lives on the main thread.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Changes]
    struct ColorTarget;

    impl ColorTarget {
        #[unsafe(method(tesseraColorChanged:))]
        fn change_color(&self, panel: &NSColorPanel) {
            let Some(color) = panel.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else {
                return;
            };
            let components = [color.redComponent(), color.greenComponent(), color.blueComponent()];
            if components.into_iter().all(f64::is_finite) {
                let rgb = components.map(|value| (value.clamp(0., 1.) * 255.).round() as u8);
                let _ = self.ivars().unbounded_send(rgb);
            }
        }
    }
);

pub(super) struct ColorPanel {
    panel: Retained<NSColorPanel>,
    _target: Retained<ColorTarget>,
}

impl ColorPanel {
    pub fn open([red, green, blue]: [u8; 3]) -> Option<(Self, UnboundedReceiver<[u8; 3]>)> {
        let mtm = MainThreadMarker::new()?;
        let panel = NSColorPanel::sharedColorPanel(mtm);
        let rgb = NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(red) / 255.,
            f64::from(green) / 255.,
            f64::from(blue) / 255.,
            1.,
        );
        panel.setShowsAlpha(false);
        panel.setColor(&rgb);
        let (changes, receiver) = unbounded();
        let target = ColorTarget::alloc(mtm).set_ivars(changes);
        // SAFETY: this class implements the single-argument action and retains its target.
        let target: Retained<ColorTarget> = unsafe {
            let target: Retained<ColorTarget> = msg_send![super(target), init];
            panel.setTarget(Some(&target));
            panel.setAction(Some(sel!(tesseraColorChanged:)));
            target
        };
        panel.orderFront(None);
        Some((
            Self {
                panel,
                _target: target,
            },
            receiver,
        ))
    }
}

impl Drop for ColorPanel {
    fn drop(&mut self) {
        // SAFETY: disconnect the panel's unretained target before dropping it.
        unsafe {
            self.panel.setTarget(None);
            self.panel.setAction(None);
        }
        self.panel.orderOut(None);
    }
}
