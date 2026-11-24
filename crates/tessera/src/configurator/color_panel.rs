use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel,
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

fn panel_target(panel: &NSColorPanel) -> Option<Retained<AnyObject>> {
    // SAFETY: `respondsToSelector:` and `target` are standard Objective-C getters on AppKit panels.
    unsafe {
        let responds: bool = msg_send![panel, respondsToSelector: sel!(target)];
        if !responds {
            return None;
        }
        msg_send![panel, target]
    }
}

fn panel_action(panel: &NSColorPanel) -> Option<Sel> {
    // SAFETY: `respondsToSelector:` and `action` are standard Objective-C getters on AppKit panels.
    unsafe {
        let responds: bool = msg_send![panel, respondsToSelector: sel!(action)];
        if !responds {
            return None;
        }
        msg_send![panel, action]
    }
}

fn should_restore_target(current: Option<&AnyObject>, expected: &AnyObject) -> bool {
    current.is_some_and(|current| std::ptr::eq(current, expected))
}

pub(super) struct ColorPanel {
    panel: Retained<NSColorPanel>,
    target: Retained<ColorTarget>,
    previous_target: Option<Retained<AnyObject>>,
    previous_action: Option<Sel>,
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
        let previous_target = panel_target(&panel);
        let previous_action = panel_action(&panel);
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
                target,
                previous_target,
                previous_action,
            },
            receiver,
        ))
    }
}

impl Drop for ColorPanel {
    fn drop(&mut self) {
        let target: &AnyObject = &self.target;
        if should_restore_target(panel_target(&self.panel).as_deref(), target) {
            // SAFETY: restore the previous target and selector before dropping our target.
            unsafe {
                self.panel.setTarget(self.previous_target.as_deref());
                self.panel.setAction(self.previous_action);
            }
        }
        self.panel.orderOut(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_guard_matches_only_owned_target() {
        let mine = NSObject::new();
        let other = NSObject::new();
        let mine_obj: &AnyObject = &mine;
        let other_obj: &AnyObject = &other;
        assert!(should_restore_target(Some(mine_obj), mine_obj));
        assert!(!should_restore_target(Some(other_obj), mine_obj));
        assert!(!should_restore_target(None, mine_obj));
    }
}
