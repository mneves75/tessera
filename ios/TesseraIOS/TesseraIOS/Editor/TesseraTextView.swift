import SwiftUI
import UIKit

struct TextRangeScrollRequest: Equatable {
    let id: UInt64
    let range: NSRange
}

private final class PasteAwareTextView: UITextView {
    private(set) var isPasting = false

    let gutterView = LineNumberGutterView()
    let highlightView = MatchHighlightOverlayView()

    var showLineNumbers = true {
        didSet {
            if oldValue != showLineNumbers {
                gutterView.isHidden = !showLineNumbers
                updateInsetsAndLayoutGutter()
            }
        }
    }

    var cachedLineStarts: [Int] = [0] {
        didSet {
            gutterView.lineStarts = cachedLineStarts
            updateInsetsAndLayoutGutter()
        }
    }

    var matchHighlights: [NSRange] = [] {
        didSet {
            if oldValue != matchHighlights {
                highlightView.matches = matchHighlights
                highlightView.setNeedsDisplay()
            }
        }
    }

    var activeMatchRange: NSRange? {
        didSet {
            if oldValue != activeMatchRange {
                highlightView.activeMatch = activeMatchRange
                highlightView.setNeedsDisplay()
            }
        }
    }

    private(set) var currentGutterWidth: CGFloat = 0

    override init(frame: CGRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        configureChrome()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        configureChrome()
    }

    private func configureChrome() {
        tintColor = .tesseraAccent
        gutterView.isUserInteractionEnabled = false
        gutterView.hostTextView = self
        highlightView.isUserInteractionEnabled = false
        highlightView.backgroundColor = .clear
        highlightView.hostTextView = self
        insertSubview(highlightView, at: 0)
        addSubview(gutterView)
    }

    func rebuildLineStartsCache() {
        let ns = (text ?? "") as NSString
        let len = ns.length
        var starts: [Int] = [0]
        starts.reserveCapacity(max(16, len / 32))
        var idx = 0
        while idx < len {
            let code = ns.character(at: idx)
            if code == 0x000A {
                starts.append(idx + 1)
            }
            idx += 1
        }
        cachedLineStarts = starts
    }

    func updateInsetsAndLayoutGutter() {
        let nextWidth: CGFloat
        if showLineNumbers {
            let lineCount = max(1, cachedLineStarts.count)
            let digits = max(3, String(lineCount).count)
            let sample = String(repeating: "8", count: digits) as NSString
            let fontWidth = sample.size(withAttributes: [.font: gutterView.numberFont]).width
            nextWidth = ceil(fontWidth + 16)
        } else {
            nextWidth = 0
        }
        if abs(currentGutterWidth - nextWidth) > 0.5 || abs(textContainerInset.left - (showLineNumbers ? nextWidth + 10 : 12)) > 0.5 {
            currentGutterWidth = nextWidth
            textContainerInset = UIEdgeInsets(
                top: 12,
                left: showLineNumbers ? nextWidth + 10 : 12,
                bottom: 18,
                right: 14
            )
            setNeedsLayout()
        }
        gutterView.setNeedsDisplay()
        if !highlightView.matches.isEmpty {
            highlightView.setNeedsDisplay()
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        bringSubviewToFront(gutterView)
        sendSubviewToBack(highlightView)
        gutterView.frame = CGRect(
            x: bounds.origin.x,
            y: bounds.origin.y,
            width: currentGutterWidth,
            height: bounds.height
        )
        let highlightFrameChanged = highlightView.frame != bounds
        if highlightFrameChanged {
            highlightView.frame = bounds
        }
        gutterView.setNeedsDisplay()
        if highlightFrameChanged || !highlightView.matches.isEmpty {
            highlightView.setNeedsDisplay()
        }
    }

    override func paste(_ sender: Any?) {
        isPasting = true
        defer { isPasting = false }
        super.paste(sender)
    }

    func lineAndColumn(at utf16Location: Int) -> (line: Int, column: Int) {
        let clamped = max(0, min(utf16Location, (text ?? "").utf16.count))
        var lo = 0
        var hi = cachedLineStarts.count - 1
        while lo <= hi {
            let mid = (lo + hi) / 2
            if cachedLineStarts[mid] <= clamped {
                lo = mid + 1
            } else {
                hi = mid - 1
            }
        }
        let lineIndex = max(0, hi)
        let lineStart = cachedLineStarts[lineIndex]
        return (lineIndex + 1, (clamped - lineStart) + 1)
    }
}

private final class LineNumberGutterView: UIView {
    weak var hostTextView: PasteAwareTextView?
    var lineStarts: [Int] = [0]
    var numberFont: UIFont = TesseraTheme.gutterUIFont(scaleStep: 0)
    var activeLineNumber: Int = 1

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .tesseraGutter
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: LineNumberGutterView, _) in
            self.setNeedsDisplay()
        }
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        backgroundColor = .tesseraGutter
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: LineNumberGutterView, _) in
            self.setNeedsDisplay()
        }
    }

    override func draw(_ rect: CGRect) {
        guard let textView = hostTextView,
              !isHidden,
              bounds.width > 4,
              bounds.height > 4,
              let ctx = UIGraphicsGetCurrentContext() else {
            return
        }

        UIColor.tesseraGutter.setFill()
        ctx.fill(bounds)

        // Hairline separator on the trailing edge of the gutter
        UIColor.tesseraHairline.setFill()
        ctx.fill(CGRect(x: bounds.width - 1.0, y: 0, width: 1.0, height: bounds.height))

        let topPoint = CGPoint(x: textView.textContainerInset.left + 2, y: textView.bounds.minY)
        let bottomPoint = CGPoint(x: textView.textContainerInset.left + 2, y: textView.bounds.maxY)

        let topOffset: Int
        if let topPos = textView.closestPosition(to: topPoint) {
            topOffset = max(0, textView.offset(from: textView.beginningOfDocument, to: topPos))
        } else {
            topOffset = 0
        }

        let bottomOffset: Int
        if let bottomPos = textView.closestPosition(to: bottomPoint) {
            bottomOffset = max(topOffset, textView.offset(from: textView.beginningOfDocument, to: bottomPos))
        } else {
            bottomOffset = (textView.text ?? "").utf16.count
        }

        let firstLineIdx = max(0, binarySearchLineIndex(for: topOffset) - 1)
        let lastLineIdx = min(lineStarts.count - 1, binarySearchLineIndex(for: bottomOffset) + 1)

        let normalAttrs: [NSAttributedString.Key: Any] = [
            .font: numberFont,
            .foregroundColor: UIColor.tertiaryLabel,
        ]
        let activeAttrs: [NSAttributedString.Key: Any] = [
            .font: numberFont,
            .foregroundColor: UIColor.tesseraAccent,
        ]

        let docLength = (textView.text ?? "").utf16.count
        let docBegin = textView.beginningOfDocument

        var drawn = 0
        for idx in firstLineIdx...lastLineIdx where drawn < 200 {
            let lineOffset = min(lineStarts[idx], docLength)
            guard let pos = textView.position(from: docBegin, offset: lineOffset) else {
                continue
            }
            let caretInText = textView.caretRect(for: pos)
            guard caretInText.origin.y.isFinite && !caretInText.isNull else {
                continue
            }
            let localRect = textView.convert(caretInText, to: self)
            if localRect.maxY < -20 || localRect.minY > bounds.height + 20 {
                continue
            }
            let lineNumber = idx + 1
            let isCurrent = lineNumber == activeLineNumber
            let label = "\(lineNumber)" as NSString
            let size = label.size(withAttributes: isCurrent ? activeAttrs : normalAttrs)
            let drawPoint = CGPoint(
                x: max(4, bounds.width - size.width - 8),
                y: localRect.minY + max(0, (localRect.height - size.height) * 0.5)
            )
            label.draw(at: drawPoint, withAttributes: isCurrent ? activeAttrs : normalAttrs)
            drawn += 1
        }
    }

    private func binarySearchLineIndex(for utf16Offset: Int) -> Int {
        var lo = 0
        var hi = lineStarts.count - 1
        while lo <= hi {
            let mid = (lo + hi) / 2
            if lineStarts[mid] <= utf16Offset {
                lo = mid + 1
            } else {
                hi = mid - 1
            }
        }
        return max(0, hi)
    }
}

private final class MatchHighlightOverlayView: UIView {
    weak var hostTextView: PasteAwareTextView?
    var matches: [NSRange] = []
    var activeMatch: NSRange?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: MatchHighlightOverlayView, _) in
            self.setNeedsDisplay()
        }
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        backgroundColor = .clear
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: MatchHighlightOverlayView, _) in
            self.setNeedsDisplay()
        }
    }

    override func draw(_ rect: CGRect) {
        guard let textView = hostTextView, !matches.isEmpty else { return }
        let docLen = (textView.text ?? "").utf16.count
        let begin = textView.beginningOfDocument
        let topPoint = CGPoint(x: max(0, textView.bounds.minX - 64), y: textView.bounds.minY)
        let bottomPoint = CGPoint(x: textView.bounds.maxX + 64, y: textView.bounds.maxY)

        let topOffset: Int
        if let topPos = textView.closestPosition(to: topPoint) {
            topOffset = max(0, textView.offset(from: begin, to: topPos))
        } else {
            topOffset = 0
        }

        let bottomOffset: Int
        if let bottomPos = textView.closestPosition(to: bottomPoint) {
            bottomOffset = min(docLen, max(topOffset, textView.offset(from: begin, to: bottomPos)) + 1)
        } else {
            bottomOffset = docLen
        }

        let visibleBounds = bounds.insetBy(dx: 0, dy: -40)
        let startIdx = firstVisibleMatchIndex(for: topOffset)

        var painted = 0
        for idx in startIdx..<matches.count where painted < 250 {
            let range = matches[idx]
            if range.location > bottomOffset {
                break
            }
            guard range.location >= 0,
                  range.length > 0,
                  range.location + range.length <= docLen,
                  let start = textView.position(from: begin, offset: range.location),
                  let end = textView.position(from: start, offset: range.length),
                  let textRange = textView.textRange(from: start, to: end) else {
                continue
            }
            let isActive = activeMatch == range
            let rects = textView.selectionRects(for: textRange)
            for selRect in rects {
                let r = textView.convert(selRect.rect, to: self)
                guard !r.isNull, !r.isEmpty else { continue }
                if r.intersects(visibleBounds) {
                    (isActive ? UIColor.tesseraActiveMatchHighlight : UIColor.tesseraMatchHighlight).setFill()
                    UIBezierPath(roundedRect: r.insetBy(dx: -1, dy: 0), cornerRadius: 3).fill()
                    painted += 1
                }
            }
        }
    }

    private func firstVisibleMatchIndex(for topOffset: Int) -> Int {
        var lo = 0
        var hi = matches.count
        while lo < hi {
            let mid = (lo + hi) / 2
            let range = matches[mid]
            if range.location &+ max(0, range.length) < topOffset {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }
}

struct TesseraTextView: UIViewRepresentable {
    let text: String
    let revision: UInt64
    let loadGeneration: UInt64
    let eolEpoch: UInt64
    let latestBulkEdit: PendingBulkEdit?
    let wrapLines: Bool
    let isEditable: Bool
    let onApplyMultiRangeEdit: ([(Int, Int)], String, Bool, UInt64) -> MultiRangeEditResult
    let onApplyCanvasEdit: (Int, Int, String, Bool, UInt64) -> CanvasEditResult
    let onApplyUndoDelta: (Int, Int, String, EolExceptionDelta, UInt64, UInt64) -> UInt64?
    let onApplyBatchUndoDelta: ([BatchUndoSegment], UInt64, UInt64) -> UInt64?
    let onConsumeBulkEdit: (UInt64) -> Void
    let onFallbackTextChange: (String, UInt64) -> Void
    var showLineNumbers: Bool = true
    var fontScaleStep: Int = 0
    var matchHighlights: [NSRange] = []
    var activeMatchRange: NSRange? = nil
    var scrollToRangeRequest: TextRangeScrollRequest? = nil
    /// Height of the banners floating over the top edge; reserved as top content inset.
    var topOverlayInset: CGFloat = 0
    var onCursorChange: ((Int, Int) -> Void)? = nil
    var onUndoStateChange: ((Bool, Bool) -> Void)? = nil
    var onTextViewReady: ((UITextView) -> Void)? = nil

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeUIView(context: Context) -> UITextView {
        let view = PasteAwareTextView()
        view.font = TesseraTheme.editorUIFont(scaleStep: fontScaleStep)
        view.gutterView.numberFont = TesseraTheme.gutterUIFont(scaleStep: fontScaleStep)
        view.autocorrectionType = .no
        view.autocapitalizationType = .none
        view.smartDashesType = .no
        view.smartQuotesType = .no
        view.smartInsertDeleteType = .no
        view.alwaysBounceVertical = true
        view.keyboardDismissMode = .interactive
        view.backgroundColor = .tesseraCanvas
        view.isEditable = isEditable
        view.isSelectable = true
        view.showLineNumbers = showLineNumbers
        view.matchHighlights = matchHighlights
        view.activeMatchRange = activeMatchRange
        view.delegate = context.coordinator
        applyWrapConfiguration(to: view, wrapLines: wrapLines)
        view.text = text
        view.rebuildLineStartsCache()
        context.coordinator.textView = view
        context.coordinator.syncedRevision = revision
        context.coordinator.syncedLoadGeneration = loadGeneration
        context.coordinator.syncedEolEpoch = eolEpoch
        context.coordinator.lastWrapLines = wrapLines
        context.coordinator.lastFontScaleStep = fontScaleStep
        context.coordinator.applyTopOverlayInset(topOverlayInset, to: view)
        onTextViewReady?(view)
        context.coordinator.emitTelemetry(from: view)
        return view
    }

    func updateUIView(_ uiView: UITextView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.textView = uiView
        context.coordinator.isUpdatingView = true
        defer { context.coordinator.isUpdatingView = false }
        if uiView.isEditable != isEditable {
            uiView.isEditable = isEditable
        }
        let targetFont = TesseraTheme.editorUIFont(scaleStep: fontScaleStep)
        if uiView.font?.pointSize != targetFont.pointSize {
            uiView.font = targetFont
            if let pasteAware = uiView as? PasteAwareTextView {
                pasteAware.gutterView.numberFont = TesseraTheme.gutterUIFont(scaleStep: fontScaleStep)
                pasteAware.updateInsetsAndLayoutGutter()
            }
            context.coordinator.lastFontScaleStep = fontScaleStep
        }
        if let pasteAware = uiView as? PasteAwareTextView {
            if pasteAware.showLineNumbers != showLineNumbers {
                pasteAware.showLineNumbers = showLineNumbers
            }
            pasteAware.matchHighlights = matchHighlights
            pasteAware.activeMatchRange = activeMatchRange
        }
        if context.coordinator.lastWrapLines != wrapLines {
            applyWrapConfiguration(to: uiView, wrapLines: wrapLines)
            context.coordinator.lastWrapLines = wrapLines
        }
        let metadataReset = context.coordinator.syncedEolEpoch != eolEpoch
        var textChangedInUI = false
        if context.coordinator.syncedLoadGeneration != loadGeneration {
            if uiView.markedTextRange != nil {
                uiView.unmarkText()
            }
            uiView.undoManager?.removeAllActions()
            uiView.text = text
            let maxLoc = (text as NSString).length
            uiView.selectedRange = NSRange(location: maxLoc, length: 0)
            context.coordinator.syncedLoadGeneration = loadGeneration
            context.coordinator.syncedEolEpoch = eolEpoch
            context.coordinator.syncedRevision = revision
            context.coordinator.needsTextReconcile = false
            context.coordinator.pendingDelegateSync = false
            textChangedInUI = true
        } else if metadataReset {
            uiView.undoManager?.removeAllActions()
            context.coordinator.syncedEolEpoch = eolEpoch
            context.coordinator.needsTextReconcile = true
            textChangedInUI = context.coordinator.reconcileTextIfNeeded(on: uiView, text: text, revision: revision)
        } else if context.coordinator.applyPendingBulkEditIfNeeded(on: uiView, bulkEdit: latestBulkEdit) {
            let appliedId = latestBulkEdit?.id
            textChangedInUI = true
            if let appliedId {
                Task { @MainActor in
                    onConsumeBulkEdit(appliedId)
                }
            }
        } else if context.coordinator.reconcileTextIfNeeded(on: uiView, text: text, revision: revision) {
            textChangedInUI = true
        }

        context.coordinator.applyTopOverlayInset(topOverlayInset, to: uiView)

        if let scrollReq = scrollToRangeRequest,
           scrollReq.id != context.coordinator.lastHandledScrollRequestId {
            context.coordinator.lastHandledScrollRequestId = scrollReq.id
            let maxLen = (uiView.text ?? "").utf16.count
            let loc = max(0, min(scrollReq.range.location, maxLen))
            let len = max(0, min(scrollReq.range.length, maxLen - loc))
            let clamped = NSRange(location: loc, length: len)
            uiView.selectedRange = clamped
            uiView.scrollRangeToVisible(clamped)
        }

        if textChangedInUI, let pasteAware = uiView as? PasteAwareTextView {
            pasteAware.rebuildLineStartsCache()
            context.coordinator.emitTelemetry(from: pasteAware)
        }
    }

    private func applyWrapConfiguration(to view: UITextView, wrapLines: Bool) {
        if wrapLines {
            view.textContainer.widthTracksTextView = true
            view.textContainer.size = CGSize(width: max(view.bounds.width, 320), height: CGFloat.greatestFiniteMagnitude)
            view.alwaysBounceHorizontal = false
        } else {
            view.textContainer.widthTracksTextView = false
            view.textContainer.size = CGSize(
                width: CGFloat.greatestFiniteMagnitude,
                height: CGFloat.greatestFiniteMagnitude
            )
            view.alwaysBounceHorizontal = true
        }
        view.setNeedsLayout()
    }

    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: TesseraTextView
        weak var textView: UITextView?
        var syncedRevision: UInt64 = 0
        var syncedLoadGeneration: UInt64 = 0
        var syncedEolEpoch: UInt64 = 0
        var undoInvalidationToken: UInt64 = 0
        var lastWrapLines: Bool = true
        var lastFontScaleStep: Int = 0
        var lastHandledScrollRequestId: UInt64 = 0
        var pendingDelegateSync = false
        /// Set when the view may hold text the model never accepted, so the next update compares
        /// even though the revision did not move.
        var needsTextReconcile = false
        /// True inside `updateUIView`, where SwiftUI drops the state changes callbacks make.
        var isUpdatingView = false
        private var topOverlayInset: CGFloat = 0

        init(parent: TesseraTextView) {
            self.parent = parent
        }

        /// Mirrors the model text into the view. Comparing a large document is linear, so it runs
        /// only when the model revision moved or an edit bypassed the delta path, not on every
        /// cursor move. Returns whether the view text was replaced.
        func reconcileTextIfNeeded(on uiView: UITextView, text: String, revision: UInt64) -> Bool {
            guard syncedRevision != revision || needsTextReconcile,
                  uiView.markedTextRange == nil else {
                return false
            }
            syncedRevision = revision
            needsTextReconcile = false
            guard !(uiView.text ?? "").utf8.elementsEqual(text.utf8) else {
                return false
            }
            let previousSelection = uiView.selectedRange
            uiView.text = text
            let maxLoc = (text as NSString).length
            let safeLoc = min(previousSelection.location, maxLoc)
            let safeLen = min(previousSelection.length, maxLoc - safeLoc)
            uiView.selectedRange = NSRange(location: safeLoc, length: safeLen)
            return true
        }

        /// Reserves room for the banners floating over the top edge. While the text is being edited
        /// the room only grows, and the text moves only when the caret would be covered; it shrinks
        /// once editing ends. A view resting at the top follows the inset, so its first line stays
        /// visible.
        func applyTopOverlayInset(_ inset: CGFloat, to view: UITextView) {
            topOverlayInset = inset
            let editing = view.isFirstResponder
            guard abs(view.contentInset.top - inset) > 0.5,
                  !editing || inset > view.contentInset.top else { return }
            let wasAtTop = view.contentOffset.y <= -view.adjustedContentInset.top + 0.5
            view.contentInset.top = inset
            view.verticalScrollIndicatorInsets.top = inset
            let top = -view.adjustedContentInset.top
            if editing, let caret = view.selectedTextRange?.start {
                let caretTop = view.caretRect(for: caret).minY
                if caretTop.isFinite {
                    view.contentOffset.y = max(top, min(view.contentOffset.y, caretTop + top))
                }
            } else if wasAtTop {
                view.contentOffset.y = top
            }
        }

        func textViewDidEndEditing(_ textView: UITextView) {
            applyTopOverlayInset(topOverlayInset, to: textView)
        }

        func emitTelemetry(from view: UITextView) {
            guard let pasteAware = view as? PasteAwareTextView else { return }
            let pos = pasteAware.lineAndColumn(at: view.selectedRange.location)
            if pasteAware.gutterView.activeLineNumber != pos.line {
                pasteAware.gutterView.activeLineNumber = pos.line
                pasteAware.gutterView.setNeedsDisplay()
            }
            guard !isUpdatingView else {
                // Report after the update, with the position the view has by then.
                Task { @MainActor [weak self, weak view] in
                    guard let self, let view else { return }
                    self.emitTelemetry(from: view)
                }
                return
            }
            parent.onCursorChange?(pos.line, pos.column)
            let canUndo = view.undoManager?.canUndo ?? false
            let canRedo = view.undoManager?.canRedo ?? false
            parent.onUndoStateChange?(canUndo, canRedo)
        }

        func scrollViewDidScroll(_ scrollView: UIScrollView) {
            guard let pasteAware = scrollView as? PasteAwareTextView else { return }
            pasteAware.gutterView.frame = CGRect(
                x: pasteAware.bounds.origin.x,
                y: pasteAware.bounds.origin.y,
                width: pasteAware.currentGutterWidth,
                height: pasteAware.bounds.height
            )
            pasteAware.gutterView.setNeedsDisplay()
            pasteAware.highlightView.frame = pasteAware.bounds
            if !pasteAware.highlightView.matches.isEmpty {
                pasteAware.highlightView.setNeedsDisplay()
            }
        }

        func textViewDidChangeSelection(_ textView: UITextView) {
            emitTelemetry(from: textView)
        }

        /// Applies a bulk edit to the text it was made on. Its id is the revision it produced, so a
        /// view that already shows it, or that is further behind, is left to
        /// `reconcileTextIfNeeded`.
        @discardableResult
        func applyPendingBulkEditIfNeeded(
            on uiView: UITextView,
            bulkEdit: PendingBulkEdit?
        ) -> Bool {
            guard let bulkEdit,
                  bulkEdit.id == parent.revision,
                  bulkEdit.id == syncedRevision &+ 1,
                  !needsTextReconcile,
                  bulkEdit.loadGeneration == syncedLoadGeneration,
                  bulkEdit.eolEpoch == syncedEolEpoch,
                  uiView.markedTextRange == nil else {
                return false
            }
            let previousSelection = uiView.selectedRange
            let oldLength = (bulkEdit.oldFragment as NSString).length
            if bulkEdit.location >= 0 && bulkEdit.location + oldLength <= uiView.textStorage.length {
                uiView.textStorage.replaceCharacters(
                    in: NSRange(location: bulkEdit.location, length: oldLength),
                    with: bulkEdit.newFragment
                )
            } else {
                uiView.text = parent.text
            }
            let maxLoc = uiView.textStorage.length
            let safeLoc = max(0, min(previousSelection.location, maxLoc))
            let safeLen = max(0, min(previousSelection.length, maxLoc - safeLoc))
            let updatedSelection = NSRange(location: safeLoc, length: safeLen)
            uiView.selectedRange = updatedSelection
            registerDeltaTransition(
                on: uiView,
                actionName: bulkEdit.actionName,
                targetGeneration: bulkEdit.loadGeneration,
                targetEolEpoch: bulkEdit.eolEpoch,
                editLocation: bulkEdit.location,
                fromFragment: bulkEdit.oldFragment,
                toFragment: bulkEdit.newFragment,
                fromSelection: previousSelection,
                toSelection: updatedSelection,
                delta: bulkEdit.exceptionDelta.inverted
            )
            syncedRevision = parent.revision
            pendingDelegateSync = false
            (uiView as? PasteAwareTextView)?.rebuildLineStartsCache()
            emitTelemetry(from: uiView)
            return true
        }

        func textView(
            _ textView: UITextView,
            shouldChangeTextIn range: NSRange,
            replacementText text: String
        ) -> Bool {
            handleSingleRangeEdit(textView: textView, range: range, replacementText: text)
        }

        func textView(
            _ textView: UITextView,
            shouldChangeTextInRanges ranges: [NSValue],
            replacementText text: String
        ) -> Bool {
            guard !ranges.isEmpty else {
                return false
            }
            if ranges.count == 1 {
                return handleSingleRangeEdit(
                    textView: textView,
                    range: ranges[0].rangeValue,
                    replacementText: text
                )
            }
            return handleMultiRangeEdit(
                textView: textView,
                ranges: ranges.map(\.rangeValue),
                replacementText: text
            )
        }

        private func handleSingleRangeEdit(
            textView: UITextView,
            range: NSRange,
            replacementText text: String
        ) -> Bool {
            let targetGeneration = syncedLoadGeneration
            let targetEolEpoch = syncedEolEpoch
            guard targetGeneration == parent.loadGeneration,
                  targetEolEpoch == parent.eolEpoch else {
                return false
            }
            if textView.markedTextRange != nil {
                pendingDelegateSync = false
                return true
            }
            guard range.location != NSNotFound else {
                return false
            }
            let isPaste = (textView as? PasteAwareTextView)?.isPasting ?? false
            let preserveBreaks = isPaste || text.containsCarriageReturnCodeUnit
            let priorTextStorage = textView.textStorage as NSAttributedString
            let priorSelection = textView.selectedRange
            let editOutcome = parent.onApplyCanvasEdit(
                range.location,
                range.length,
                text,
                preserveBreaks,
                targetGeneration
            )
            guard editOutcome.accepted else {
                return false
            }
            guard editOutcome.changed else {
                let clampedSelection = max(0, min(editOutcome.selectionLocation, textView.textStorage.length))
                textView.selectedRange = NSRange(location: clampedSelection, length: 0)
                syncedRevision = editOutcome.updatedRevision
                pendingDelegateSync = false
                emitTelemetry(from: textView)
                return false
            }
            if editOutcome.requiresExplicitTextStorageSync {
                let editRange = NSRange(
                    location: editOutcome.widenedLocation,
                    length: editOutcome.widenedLength
                )
                let normalized = editOutcome.normalizedReplacement
                if editOutcome.changed,
                   editRange.location >= 0,
                   editRange.location + editRange.length <= textView.textStorage.length {
                    let replacedSubstring = priorTextStorage.attributedSubstring(from: editRange).string
                    textView.textStorage.replaceCharacters(in: editRange, with: normalized)
                    let clampedSelection = max(0, min(editOutcome.selectionLocation, textView.textStorage.length))
                    let updatedSelection = NSRange(location: clampedSelection, length: 0)
                    textView.selectedRange = updatedSelection
                    let actionName = isPaste ? "Paste" : (text.isEmpty ? "Delete" : "Typing")
                    registerDeltaTransition(
                        on: textView,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        editLocation: editRange.location,
                        fromFragment: replacedSubstring,
                        toFragment: normalized,
                        fromSelection: priorSelection,
                        toSelection: updatedSelection,
                        delta: editOutcome.exceptionDelta.inverted
                    )
                } else {
                    needsTextReconcile = true
                }
                syncedRevision = editOutcome.updatedRevision
                pendingDelegateSync = false
                (textView as? PasteAwareTextView)?.rebuildLineStartsCache()
                emitTelemetry(from: textView)
                return false
            }
            pendingDelegateSync = true
            return true
        }

        private func handleMultiRangeEdit(
            textView: UITextView,
            ranges: [NSRange],
            replacementText text: String
        ) -> Bool {
            let targetGeneration = syncedLoadGeneration
            let targetEolEpoch = syncedEolEpoch
            guard targetGeneration == parent.loadGeneration,
                  targetEolEpoch == parent.eolEpoch,
                  textView.markedTextRange == nil,
                  !ranges.contains(where: { $0.location == NSNotFound }) else {
                return false
            }
            let sorted = ranges.sorted { $0.location < $1.location }
            let pairs = sorted.map { ($0.location, $0.length) }
            let isPaste = (textView as? PasteAwareTextView)?.isPasting ?? false
            let preserveBreaks = isPaste || text.containsCarriageReturnCodeUnit
            let result = parent.onApplyMultiRangeEdit(pairs, text, preserveBreaks, targetGeneration)
            guard result.accepted else {
                return false
            }
            guard result.changed, !result.forwardSegments.isEmpty else {
                syncedRevision = result.updatedRevision
                pendingDelegateSync = false
                emitTelemetry(from: textView)
                return false
            }

            let priorSelection = textView.selectedRange
            let priorStorage = textView.textStorage as NSAttributedString
            let storageLength = priorStorage.length
            guard result.forwardSegments.allSatisfy({
                $0.utf16Location >= 0 && $0.utf16Location + $0.utf16Length <= storageLength
            }) else {
                return false
            }

            var replacedFragments: [String] = []
            replacedFragments.reserveCapacity(result.forwardSegments.count)
            for seg in result.forwardSegments {
                replacedFragments.append(
                    priorStorage.attributedSubstring(
                        from: NSRange(location: seg.utf16Location, length: seg.utf16Length)
                    ).string
                )
            }

            textView.textStorage.beginEditing()
            for seg in result.forwardSegments.reversed() {
                textView.textStorage.replaceCharacters(
                    in: NSRange(location: seg.utf16Location, length: seg.utf16Length),
                    with: seg.replacement
                )
            }
            textView.textStorage.endEditing()

            let clampedCaret = max(0, min(result.selectionLocation, textView.textStorage.length))
            let updatedSelection = NSRange(location: clampedCaret, length: 0)
            textView.selectedRange = updatedSelection

            let actionName = isPaste ? "Paste" : (text.isEmpty ? "Delete" : "Typing")
            let inverseSegments = Self.invertBatchSegments(
                result.forwardSegments,
                replacedFragments: replacedFragments
            )
            registerBatchDeltaTransition(
                on: textView,
                actionName: actionName,
                targetGeneration: targetGeneration,
                targetEolEpoch: targetEolEpoch,
                segments: inverseSegments,
                fromSelection: priorSelection,
                toSelection: updatedSelection
            )

            syncedRevision = result.updatedRevision
            pendingDelegateSync = false
            (textView as? PasteAwareTextView)?.rebuildLineStartsCache()
            emitTelemetry(from: textView)
            return false
        }

        private static func invertBatchSegments(
            _ segments: [BatchUndoSegment],
            replacedFragments: [String]
        ) -> [BatchUndoSegment] {
            var inverted: [BatchUndoSegment] = []
            inverted.reserveCapacity(segments.count)
            var cumulativeUtf16Delta = 0
            var cumulativeByteDelta = 0
            for (index, seg) in segments.enumerated() {
                let replacementUtf16 = (seg.replacement as NSString).length
                let replacementUtf8 = seg.replacement.utf8.count
                let invLocation = seg.utf16Location + cumulativeUtf16Delta
                let invByteStart = seg.byteStart + cumulativeByteDelta
                inverted.append(BatchUndoSegment(
                    utf16Location: invLocation,
                    utf16Length: replacementUtf16,
                    replacement: replacedFragments[index],
                    byteStart: invByteStart,
                    byteEnd: invByteStart + replacementUtf8,
                    removedLocalExceptions: seg.addedLocalExceptions,
                    addedLocalExceptions: seg.removedLocalExceptions
                ))
                cumulativeUtf16Delta += replacementUtf16 - seg.utf16Length
                cumulativeByteDelta += replacementUtf8 - (seg.byteEnd - seg.byteStart)
            }
            return inverted
        }

        private func registerBatchDeltaTransition(
            on textView: UITextView,
            actionName: String,
            targetGeneration: UInt64,
            targetEolEpoch: UInt64,
            segments: [BatchUndoSegment],
            fromSelection: NSRange,
            toSelection: NSRange
        ) {
            let expectedUndoToken = undoInvalidationToken
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.undoInvalidationToken == expectedUndoToken,
                          target.syncedLoadGeneration == targetGeneration,
                          target.syncedEolEpoch == targetEolEpoch,
                          !segments.isEmpty,
                          let view = target.textView else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    let storage = view.textStorage as NSAttributedString
                    let storageLength = storage.length
                    guard segments.allSatisfy({
                        $0.utf16Location >= 0 && $0.utf16Location + $0.utf16Length <= storageLength
                    }) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    var replacedFragments: [String] = []
                    replacedFragments.reserveCapacity(segments.count)
                    for seg in segments {
                        replacedFragments.append(
                            storage.attributedSubstring(
                                from: NSRange(location: seg.utf16Location, length: seg.utf16Length)
                            ).string
                        )
                    }
                    guard let restoredRevision = target.parent.onApplyBatchUndoDelta(
                        segments,
                        targetGeneration,
                        targetEolEpoch
                    ) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    view.textStorage.beginEditing()
                    for seg in segments.reversed() {
                        view.textStorage.replaceCharacters(
                            in: NSRange(location: seg.utf16Location, length: seg.utf16Length),
                            with: seg.replacement
                        )
                    }
                    view.textStorage.endEditing()
                    let maxLoc = view.textStorage.length
                    let safeLoc = max(0, min(fromSelection.location, maxLoc))
                    let safeLen = max(0, min(fromSelection.length, maxLoc - safeLoc))
                    view.selectedRange = NSRange(location: safeLoc, length: safeLen)
                    target.syncedRevision = restoredRevision
                    let redoSegments = Self.invertBatchSegments(
                        segments,
                        replacedFragments: replacedFragments
                    )
                    target.registerBatchDeltaTransition(
                        on: view,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        segments: redoSegments,
                        fromSelection: toSelection,
                        toSelection: fromSelection
                    )
                    (view as? PasteAwareTextView)?.rebuildLineStartsCache()
                    target.emitTelemetry(from: view)
                }
            }
            textView.undoManager?.setActionName(actionName)
        }

        func textViewDidChange(_ textView: UITextView) {
            guard syncedLoadGeneration == parent.loadGeneration else {
                return
            }
            (textView as? PasteAwareTextView)?.rebuildLineStartsCache()
            if pendingDelegateSync {
                pendingDelegateSync = false
                syncedRevision = parent.revision
                emitTelemetry(from: textView)
                return
            }
            parent.onFallbackTextChange(textView.text ?? "", syncedLoadGeneration)
            needsTextReconcile = true
            emitTelemetry(from: textView)
        }

        private func registerDeltaTransition(
            on textView: UITextView,
            actionName: String,
            targetGeneration: UInt64,
            targetEolEpoch: UInt64,
            editLocation: Int,
            fromFragment: String,
            toFragment: String,
            fromSelection: NSRange,
            toSelection: NSRange,
            delta: EolExceptionDelta
        ) {
            let toFragLength = (toFragment as NSString).length
            let expectedUndoToken = undoInvalidationToken
            textView.undoManager?.registerUndo(withTarget: self) { target in
                MainActor.assumeIsolated {
                    guard target.undoInvalidationToken == expectedUndoToken,
                          target.syncedLoadGeneration == targetGeneration,
                          target.syncedEolEpoch == targetEolEpoch,
                          let view = target.textView,
                          editLocation >= 0,
                          editLocation + toFragLength <= view.textStorage.length,
                          let restoredRevision = target.parent.onApplyUndoDelta(
                              editLocation,
                              toFragLength,
                              fromFragment,
                              delta,
                              targetGeneration,
                              targetEolEpoch
                          ) else {
                        target.undoInvalidationToken &+= 1
                        let liveView = target.textView
                        Task { @MainActor in
                            liveView?.undoManager?.removeAllActions()
                        }
                        return
                    }
                    view.textStorage.replaceCharacters(
                        in: NSRange(location: editLocation, length: toFragLength),
                        with: fromFragment
                    )
                    let maxLoc = view.textStorage.length
                    let safeLoc = max(0, min(fromSelection.location, maxLoc))
                    let safeLen = max(0, min(fromSelection.length, maxLoc - safeLoc))
                    view.selectedRange = NSRange(location: safeLoc, length: safeLen)
                    target.syncedRevision = restoredRevision
                    target.registerDeltaTransition(
                        on: view,
                        actionName: actionName,
                        targetGeneration: targetGeneration,
                        targetEolEpoch: targetEolEpoch,
                        editLocation: editLocation,
                        fromFragment: toFragment,
                        toFragment: fromFragment,
                        fromSelection: toSelection,
                        toSelection: fromSelection,
                        delta: delta.inverted
                    )
                    (view as? PasteAwareTextView)?.rebuildLineStartsCache()
                    target.emitTelemetry(from: view)
                }
            }
            textView.undoManager?.setActionName(actionName)
        }
    }
}
