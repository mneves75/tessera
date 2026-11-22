use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel,
};
use objc2_app_kit::{NSFont, NSFontManager, NSFontPanel, NSFontTraitMask};
use objc2_foundation::{NSObject, NSString};

pub(super) struct Font {
    pub family: String,
    pub points: i32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Default)]
pub(super) struct FontChange {
    pub family: Option<String>,
    pub points: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

type Changes = UnboundedSender<FontChange>;

define_class!(
    // SAFETY: NSObject permits subclasses, and these ivars are main-thread only.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Changes]
    struct FontTarget;

    impl FontTarget {
        #[unsafe(method(changeFont:))]
        fn change_font(&self, manager: &NSFontManager) {
            let Some(selected) = manager.selectedFont() else {
                return;
            };
            let converted = manager.convertFont(&selected);
            let (Some(before), Some(after)) = (read_font(manager, &selected), read_font(manager, &converted)) else {
                return;
            };
            let change = FontChange {
                family: (before.family != after.family).then_some(after.family),
                points: (before.points != after.points).then_some(after.points),
                bold: (before.bold != after.bold).then_some(after.bold),
                italic: (before.italic != after.italic).then_some(after.italic),
            };
            manager.setSelectedFont_isMultiple(&converted, false);
            let _ = self.ivars().unbounded_send(change);
        }
    }
);

fn read_font(manager: &NSFontManager, font: &NSFont) -> Option<Font> {
    let points = font.pointSize().round();
    if !(1.0..=f64::from(i32::MAX)).contains(&points) {
        return None;
    }
    let traits = manager.traitsOfFont(font);
    Some(Font {
        family: font.familyName()?.to_string(),
        points: points as i32,
        bold: traits.contains(NSFontTraitMask::BoldFontMask),
        italic: traits.contains(NSFontTraitMask::ItalicFontMask),
    })
}

pub(super) struct FontPanel {
    manager: Retained<NSFontManager>,
    panel: Retained<NSFontPanel>,
    target: Retained<FontTarget>,
    previous_target: Option<Retained<AnyObject>>,
    previous_action: Sel,
}

impl FontPanel {
    pub fn open(font: &Font) -> Option<(Self, UnboundedReceiver<FontChange>)> {
        let mtm = MainThreadMarker::new()?;
        let manager = NSFontManager::sharedFontManager(mtm);
        let mut traits = NSFontTraitMask::empty();
        traits.set(NSFontTraitMask::BoldFontMask, font.bold);
        traits.set(NSFontTraitMask::ItalicFontMask, font.italic);
        let points = f64::from(font.points);
        let selected = [
            (font.family.as_str(), traits),
            (font.family.as_str(), NSFontTraitMask::empty()),
            ("Menlo", traits),
        ]
        .into_iter()
        .find_map(|(family, traits)| {
            manager.fontWithFamily_traits_weight_size(
                &NSString::from_str(family),
                traits,
                5,
                points,
            )
        })
        .unwrap_or_else(|| NSFont::systemFontOfSize(points));
        let panel = manager.fontPanel(true)?;
        let (changes, receiver) = unbounded();
        let target = FontTarget::alloc(mtm).set_ivars(changes);
        let previous_target = manager.target();
        let previous_action = manager.action();
        // SAFETY: the retained target implements changeFont: and outlives its registration.
        let target: Retained<FontTarget> = unsafe {
            let target: Retained<FontTarget> = msg_send![super(target), init];
            manager.setTarget(Some(&target));
            manager.setAction(sel!(changeFont:));
            manager.setSelectedFont_isMultiple(&selected, false);
            manager.orderFrontFontPanel(None);
            target
        };
        Some((
            Self {
                manager,
                panel,
                target,
                previous_target,
                previous_action,
            },
            receiver,
        ))
    }
}

impl Drop for FontPanel {
    fn drop(&mut self) {
        let target: &AnyObject = &self.target;
        if self
            .manager
            .target()
            .as_deref()
            .is_some_and(|current| std::ptr::eq(current, target))
        {
            // SAFETY: restore the previous target and selector before dropping our target.
            unsafe {
                self.manager.setTarget(self.previous_target.as_deref());
                self.manager.setAction(self.previous_action);
            }
        }
        self.panel.orderOut(None);
    }
}
