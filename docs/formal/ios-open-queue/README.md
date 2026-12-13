# TesseraIOS external URL queue

[IOSOpenQueue.tla](IOSOpenQueue.tla) models the top-level reveal, open,
and dismissal path in
[DocumentBrowserView.swift](../../../ios/TesseraIOS/TesseraIOS/DocumentBrowserView.swift#L71).
The bound is three distinct canonical URL arrivals. A settled request has either
reached the editor or reported a reveal or open error.

| Model action | Source and meaning |
| --- | --- |
| `ReceiveURL` | `openExternalURL` starts reveal when idle and appends to the queue when a reveal, open or modal presentation is already active. An arrival while the presented controller dismisses also requests a drain. |
| `Revealed`, `OpenFinished` | The reveal callback proceeds to `presentDocument` or presents an error. The document open callback presents the editor or an error. |
| `TapOK`, `Dismissed` | The failure alert's OK handler can request a drain before UIKit finishes dismissing it. Editor dismissal schedules a drain from its completion. |
| `Drain` | `drainQueuedExternalURLs` takes the oldest queued URL when idle and retries if a presenter is dismissing with a nonempty queue. |

`MutNoLateArrivalDrain` recreates the stranded request. First the error alert's
OK handler runs the drain while the queue is empty. Before UIKit completes
dismissal, an external URL then sees the still-presented alert and queues. With
no later drain, the browser can stay idle with this request pending indefinitely.
`MutNoAlertDrain` and `MutNoDismissRetry` check the separate roles of the alert
callback and the retry during dismissal.

The liveness check assumes reveal and open operations finish, users acknowledge
alerts and close editors, UIKit delivers dismissal completions, and enabled
drain tasks eventually run. The model coalesces multiple pending drain tasks to
one signal. It covers arrivals to an attached controller and top-level open
failure alerts. Scene attachment, repeated aliases, nested modals and
reveal/import callback suppression are outside the bound.
