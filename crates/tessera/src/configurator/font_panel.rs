use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use npp_core::theme::{appkit_weight_to_css, css_weight_to_appkit, face_name_for_storage};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel,
};
use objc2_app_kit::{NSFont, NSFontManager, NSFontPanel, NSFontTraitMask};
use objc2_foundation::{NSObject, NSString};

pub(crate) struct Font {
    pub family: String,
    pub postscript_name: Option<String>,
    pub weight: u16,
    pub points: i32,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FontChange {
    pub family: Option<String>,
    pub points: Option<i32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FontSnapshot {
    face_name: String,
    points: i32,
    bold: bool,
    italic: bool,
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
            let change = compute_font_change(&before, &after);
            manager.setSelectedFont_isMultiple(&converted, false);
            let _ = self.ivars().unbounded_send(change);
        }
    }
);

fn compute_font_change(before: &FontSnapshot, after: &FontSnapshot) -> FontChange {
    FontChange {
        family: (before.face_name != after.face_name).then(|| after.face_name.clone()),
        points: (before.points != after.points).then_some(after.points),
        bold: (before.bold != after.bold).then_some(after.bold),
        italic: (before.italic != after.italic).then_some(after.italic),
    }
}

fn read_font(manager: &NSFontManager, font: &NSFont) -> Option<FontSnapshot> {
    let points = font.pointSize().round();
    if !(1.0..=f64::from(i32::MAX)).contains(&points) {
        return None;
    }
    let traits = manager.traitsOfFont(font);
    let postscript = font.fontName().to_string();
    let faces = crate::themes::core_text_faces();
    let (family, weight, italic, display_name) =
        if let Some(face) = crate::themes::face_by_postscript(&postscript) {
            (
                face.family.clone(),
                face.weight,
                face.italic || traits.contains(NSFontTraitMask::ItalicFontMask),
                (!face.display_name.is_empty()).then(|| face.display_name.clone()),
            )
        } else {
            let family = font.familyName()?.to_string();
            let weight = if traits.contains(NSFontTraitMask::BoldFontMask) {
                appkit_weight_to_css(manager.weightOfFont(font)).max(700)
            } else {
                appkit_weight_to_css(manager.weightOfFont(font))
            };
            let display = font.displayName().map(|name| name.to_string());
            (
                family,
                weight,
                traits.contains(NSFontTraitMask::ItalicFontMask),
                display,
            )
        };
    let (face_name, bold) = face_name_for_storage(&family, weight, display_name.as_deref(), faces);
    Some(FontSnapshot {
        face_name,
        points: points as i32,
        bold,
        italic,
    })
}

fn seed_ns_font(manager: &NSFontManager, font: &Font) -> Retained<NSFont> {
    let points = f64::from(font.points.max(1));
    let base_weight = if font.weight == 0 { 400 } else { font.weight };
    let effective_weight = if font.bold {
        base_weight.max(700)
    } else {
        base_weight
    };
    let postscript =
        crate::themes::postscript_for_family_weight(&font.family, effective_weight, font.italic)
            .or_else(|| {
                (!font.bold || base_weight >= 700)
                    .then(|| font.postscript_name.clone())
                    .flatten()
            });
    if let Some(ps) = postscript
        && let Some(mut seeded) = NSFont::fontWithName_size(&NSString::from_str(&ps), points)
    {
        if font.italic {
            seeded = manager.convertFont_toHaveTrait(&seeded, NSFontTraitMask::ItalicFontMask);
        }
        return seeded;
    }
    let mut traits = NSFontTraitMask::empty();
    traits.set(NSFontTraitMask::BoldFontMask, effective_weight >= 700);
    traits.set(NSFontTraitMask::ItalicFontMask, font.italic);
    let appkit_weight = css_weight_to_appkit(effective_weight);
    [
        (font.family.as_str(), traits, appkit_weight),
        (font.family.as_str(), NSFontTraitMask::empty(), 5),
        ("Menlo", traits, appkit_weight),
    ]
    .into_iter()
    .find_map(|(family, traits, weight)| {
        manager.fontWithFamily_traits_weight_size(
            &NSString::from_str(family),
            traits,
            weight,
            points,
        )
    })
    .unwrap_or_else(|| NSFont::systemFontOfSize(points))
}

pub(crate) struct FontPanel {
    manager: Retained<NSFontManager>,
    panel: Retained<NSFontPanel>,
    target: Retained<FontTarget>,
    previous_target: Option<Retained<AnyObject>>,
    previous_action: Sel,
}

impl FontPanel {
    pub(crate) fn open(font: &Font) -> Option<(Self, UnboundedReceiver<FontChange>)> {
        let mtm = MainThreadMarker::new()?;
        let manager = NSFontManager::sharedFontManager(mtm);
        let selected = seed_ns_font(&manager, font);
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
            self.panel.orderOut(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(face_name: &str, points: i32, bold: bool, italic: bool) -> FontSnapshot {
        FontSnapshot {
            face_name: face_name.to_owned(),
            points,
            bold,
            italic,
        }
    }

    #[test]
    fn weight_change_within_same_family_emits_face_name_and_clears_bold() {
        let regular = snapshot("Geist Mono", 11, false, false);
        let semibold = snapshot("Geist Mono SemiBold", 11, false, false);
        let bold = snapshot("Geist Mono", 11, true, false);
        let semibold_italic = snapshot("Geist Mono SemiBold", 11, false, true);

        assert_eq!(
            compute_font_change(&regular, &semibold),
            FontChange {
                family: Some("Geist Mono SemiBold".to_owned()),
                points: None,
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            compute_font_change(&bold, &semibold),
            FontChange {
                family: Some("Geist Mono SemiBold".to_owned()),
                points: None,
                bold: Some(false),
                italic: None,
            }
        );
        assert_eq!(
            compute_font_change(&semibold, &regular),
            FontChange {
                family: Some("Geist Mono".to_owned()),
                points: None,
                bold: None,
                italic: None,
            }
        );
        assert_eq!(
            compute_font_change(&semibold, &semibold_italic),
            FontChange {
                family: None,
                points: None,
                bold: None,
                italic: Some(true),
            }
        );
        assert_eq!(
            compute_font_change(&regular, &bold),
            FontChange {
                family: None,
                points: None,
                bold: Some(true),
                italic: None,
            }
        );
    }
}
