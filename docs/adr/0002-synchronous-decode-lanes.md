# 解碼全同步，不引入 async runtime

所有 decoder 與子行程都是同步阻塞呼叫，只跑在專用的 worker lane 上；UI thread 每幀 poll 事件，不等待任何解碼。取消靠 generation 與檢查點，不靠 future 的 drop。本專案沒有網路 I/O，而 tokio 的 `spawn_blocking` 不可 abort、rayon 沒有取消 API；async 只會多一層 runtime、`Send` 約束與除錯難度。

## Consequences

取消無法打斷單一 decode（`image` 的 API 限制）：換圖最壞要等目前 decode 跑完（100 MP 約 1–3 秒），結果丟棄後才開始新圖。這個等待時間被接受，並以「保留舊圖直到新圖就緒」的 UI 行為掩蓋。
