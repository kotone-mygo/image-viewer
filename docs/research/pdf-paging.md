# PDF 換頁與 `pdftoppm`／`pdfinfo` 子行程

> 對應 issue：[kotone-mygo/image-viewer#12](https://github.com/kotone-mygo/image-viewer/issues/12)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)「Rust 影像檢視器 v1.1 規格」）
> 調查／量測日期：**2026-12-10**。分支 `research/pdf-paging`，基底 `main` 52241a9。所有版本與數字都在當日查證，非憑記憶。
> 方法：一級來源＝poppler **26.01.0** 原始碼（tag `poppler-26.01.0`，淺 clone）、同版 `utils/pdftoppm.1`／`pdfinfo.1` man page、`pdftoppm --help`、Ubuntu 26.04 套件 metadata。凡屬工程判斷會標「工程判斷」；未量測或未驗證的項目集中在 §9。
> 量測環境：Ubuntu 26.04.1 LTS／WSL2、12 執行緒、無 GPU、無 sudo。系統**尚未**安裝 poppler-utils（#24 未完成），量測使用的是從 `poppler-utils_26.01.0-2ubuntu0.3_amd64.deb`＋`libpoppler156`（同版）以 `dpkg-deb -x` 解到 scratch、用 `LD_LIBRARY_PATH` 執行的**同一批 binary**（`pdftoppm -v` → `pdftoppm version 26.01.0`）；與系統安裝的差別只有動態連結路徑與 `/usr/bin` symlink。
> 量測可信度：機器同時有其他 agent 在跑，load average 2.2–14.5。時間是 5–15 次取**最小值**（`cpu` ＝ child 的 user+sys），高負載時 wall 可膨脹到 3 倍。這些是 regression baseline，不是 release gate（同 §4.5 的規則）。

---

## 0. TL;DR

1. **render 用 PPM（預設輸出），不要用 `-png`。** A4／150 dpi：PPM 28.4 ms、6.53 MB；JPEG q90 29.5 ms、460 KB；**PNG 331–515 ms**、510 KB。PNG 慢一個數量級（11–21 倍）的原因是 poppler 的 `PNGWriter` 固定 `Z_BEST_COMPRESSION`（`goo/PNGWriter.cc:123`）。
2. **一次 render 的 argv 可以固定成**：`pdftoppm -f N -l N -scale-to <box> -cropbox -singlefile <絕對路徑> <暫存前綴>`；`<box>` 直接對應 `RenderRequest.max_dimension`（`-scale-to` 是「長邊 ≤ N」）。前綴**不要帶副檔名**（`-singlefile` 會自己加 `.ppm`；帶了會變 `x.ppm.ppm`，用 `-png` 時則是 `x.png.png`）。
3. **頁數用 `pdfinfo <abs>` 的 `Pages:` 行**，regex `^Pages:\s+(\d+)$`。成本 6.4–7.1 ms CPU，1／12／500 頁都一樣；`-f`／`-l` **不影響** `Pages:`（只會多印 `Page N size`），取頁數不必加。
4. **A4 尺寸**：595.276×841.89 pt → 150 dpi = **1241×1754 px**（`ceil`，`pdftoppm.cc:285`）；300 dpi = 2481×3508；256 px 縮圖 = 182×256。`-r 150` 與 `-scale-to 1754` 等價（同一張圖）。
5. **換頁成本 ≈40–60 ms**（render 28 ms＋6.5 MB 讀取＋RGB→RGBA），對 1.5 s 目標有 25 倍以上餘裕 → **v1.1 不需要 prefetch**；page cache 建議 64 MB（150 dpi 8.7 MB/頁 → 7 頁），並計入 1.5 GB decoded 預算。
6. **`pdfinfo` 的 `Page size` 是 CropBox，但 `pdftoppm` 預設畫 MediaBox**（實測 1241×1754 vs 1032×1546）→ 兩邊要一致就**一律加 `-cropbox`**。
7. **`/Rotate` 已烘進像素**：`/Rotate 90` 的 A4 在 `-r 150` 下輸出 1754×1241。`Frame.orientation` 對 PDF 永遠是 `Normal`；`SourceMeta.size` 要自己依 `Page rot` 換軸。
8. **錯誤分類**：加密（exit 1＋`Incorrect password`）→ `Unsupported`；損壞／0 頁／`/Count` 不實 → `Corrupt`；缺 `pdftoppm` → `Unavailable`；逾時／其他非零（含 exit 99）→ `External`；頁索引越界是 app 先驗證，不該發生（→ `Internal`）。
9. **版本**：Ubuntu 26.04 的 `poppler-utils` 是 **26.01.0-2ubuntu0.3**（upstream 26.01.0 於 2026-01-06 tag；最新 upstream 是 26.12.0，2026-12-03）。**不需要版本下限**：主要路徑的旗標最年輕的是 `-singlefile`（0.17.0），JPEG 備案才要 `-jpegopt`（0.58.0，2019）；只探測存在性（`pdftoppm -v`，輸出在 **stderr**、exit 0）。
10. **縮圖**：`-f 1 -l 1 -scale-to 256 -singlefile`，每個 PDF 12.6–13.7 ms CPU（含 process 啟動）；100 個 PDF 序列 1.36 s。`ThumbKey` **不需要頁號**（縮圖固定第 1 頁）。

---

## 1. 版本與環境快照（2026-12-10）

### 1.1 版本

| 項目 | 版本／值 | 來源 |
| --- | --- | --- |
| OS | Ubuntu 26.04.1 LTS（resolute） | `/etc/os-release` |
| `poppler-utils`（apt 候選） | **26.01.0-2ubuntu0.3**（resolute-updates／security）；release pocket 另有 26.01.0-2build2 | `apt-cache policy poppler-utils` |
| 套件大小 | deb 231,296 bytes；Installed-Size 856 KB；`Depends: libpoppler156 (= 26.01.0-2ubuntu0.3)` | `dpkg-deb -I`／`apt-cache show` |
| 實測 binary | `pdftoppm version 26.01.0`、`pdfinfo version 26.01.0` | 解包後的 `-v`（stderr） |
| upstream tag | `poppler-26.01.0` @ 2026-01-06（commit `5717f3a8`） | `git log -1 --format=%ci` |
| upstream 最新 | `poppler-26.12.0` @ 2026-12-03（commit `ef7b814a`） | 同上（`git fetch tag`） |
| 授權 | GPL-2.0（`COPYING`） | 研究 [#3](https://github.com/kotone-mygo/image-viewer/issues/3) 已記錄；ADR-0003 已接受 |

### 1.2 用到的旗標與引進版本

| 旗標 | 引進 release | 用途 |
| --- | --- | --- |
| `-f`／`-l`／`-r` | 未逐一追（遠早於 0.17） | 頁範圍、DPI |
| `-singlefile` | **0.17.0** | 檔名不加頁碼 |
| `-cropbox` | **0.14.1** | 用 CropBox（對齊 `pdfinfo` 的 `Page size`） |
| `-jpegopt quality=` | **0.58.0**（2019） | JPEG 品質 |
| `-jpegopt optimize=` | 0.68.0 | 不用 |
| `-progress` | 21.03.0 | 不用（單頁 render） |
| `-forcenum` | 0.75.0 | 不用 |

→ **沒有必要版本下限**（工程判斷）：主要路徑只用 `-f/-l/-r/-scale-to/-cropbox/-singlefile`，最年輕的是 0.17.0；JPEG 備案再加 `-jpegopt`（0.58.0）。Ubuntu 22.04 的 22.02 已全部滿足。建議只做存在性探測，不解析版本號：

```text
pdftoppm -v        # 輸出在 stderr："pdftoppm version 26.01.0"；exit 0
pdfinfo -v         # 同上；兩者同一個套件
```

量測：`pdftoppm -v` 5.7–5.9 ms CPU。spawn 失敗（`ENOENT`）→ `Unavailable { component: "poppler-utils", hint: "sudo apt install poppler-utils" }`。探測結果在 **Session** 內快取一次。

---

## 2. 頁數：`pdfinfo`

### 2.1 指令與解析

```text
pdfinfo <絕對路徑>
```

- 取 `Pages:` 一行即可：實測格式是 `Pages:` 加 11 個空白再加數字（`Pages:           12`），source 也固定這樣印（`pdfinfo.cc:803`）。解析用 `^Pages:\s+(\d+)$`，不要用 `split()` 猜。
- **不要加 `-f`／`-l`**：它們不改變 `Pages:`，只把 `Page size`／`Page rot` 換成逐頁的 `Page N size`／`Page N rot`（man page：`-f` 「If multiple pages are requested … the size of each requested page … are printed. Otherwise, only page one is examined.」）。
- 其他可用欄位：`Page size`（**CropBox**，`pdfinfo.cc:836`）、`Page rot`（0/90/180/270）、`Encrypted:`（`yes (print:… copy:… algorithm:AES-256)`）、`PDF version`。
- 需要**第 N 頁**尺寸時：`pdfinfo -f N -l N <abs>`（實測 6–7 ms，輸出 `Page    5 size:` 與 `Page    5 rot:`）；`-box` 另外給 `Page 1 MediaBox`／`CropBox` 四邊座標。
- stderr 是固定英文（`error()` 直寫 stderr、無 gettext，`poppler/Error.cc:74`；`LANG=zh_TW.UTF-8` 實測仍英文），可以安全地用字串比對做輔助分類。

### 2.2 成本

| 檔案 | 量測 |
| --- | --- |
| 1 頁 | 6.4 ms CPU／6.7 ms wall |
| 12 頁 | 7 ms |
| 500 頁（2.25 MB） | 7.3 ms |
| 500 頁＋`-f 1 -l 1` | 7.2 ms（沒有比較便宜，也沒有比較貴） |

`Pages:` 來自 Catalog 的 `/Count`，不逐頁走訪（`pdfinfo.cc:803` 直接 `getNumPages()`）→ **頁數不影響 probe 成本**。

### 2.3 失敗模式（全部實測）

| 情境 | exit | stderr（原文） | 判讀 |
| --- | --- | --- | --- |
| 正常 | 0 | （空） | — |
| 加密，無密碼 | **1** | `Command Line Error: Incorrect password` | 需要密碼 |
| 加密，`-upw user` 正確 | 0 | （空） | 可讀；`Encrypted: yes (… print:yes …)` |
| 截斷／壞 xref | **1** | `Syntax Error: Couldn't find trailer dictionary` ×2、`Couldn't read xref table` | 損壞 |
| 不是 PDF（PNG 改名） | **1** | `Syntax Warning: May not be a PDF file (continuing anyway)`＋xref 錯誤 | 損壞 |
| 檔案不存在 | **1** | `I/O Error: Couldn't open file '<path>': No such file or directory.` | `Io`（app 端先 `stat` 可避免） |
| 頁範圍錯（`-f 9` 對 1 頁文件） | **99** | `Command Line Error: Wrong page range given: the first page (9) can not be after the last page (1).` | app 不該查超出 `Pages:` 的頁 |
| **0 頁**（`/Count 0`） | **99** | `Syntax Error: Invalid page count 0` ＋ `Command Line Error: Wrong page range given: the first page (1) can not be after the last page (0).` | `Corrupt`（poppler 不承認「合法空文件」） |
| **`/Count` 不實**（999999 > 物件數） | **99** | `Syntax Error: Page count (999999) larger than number of objects (256)` ＋ 同上 | `Corrupt` |

關鍵事實：**0 頁不是「可開啟但沒內容」**。`Catalog.cc:898-903` 對 `numPages <= 0` 或 `numPages > xref->getNumObjects()` 一律報 syntax error 並把 `numPages` 設成 0，接著頁範圍檢查失敗；`pdfinfo` 預設 `exitCode = 99`（`pdfinfo.cc:925`）。所以「零頁」對應 `Corrupt`，不是新的空狀態。

**超大頁數**：真正的 500 頁文件量測正常；`/Count` 造假的會被物件數上限擋掉（同上）。app 不需要頁數上限；記憶體是 O(快取的頁)，不是 O(總頁數)。

---

## 3. 單頁 render

### 3.1 指令模板與檔名

```text
# 取頁數／尺寸
pdfinfo <abs.pdf>

# 單頁 render（推薦：預設 PPM 輸出）
pdftoppm -f <N> -l <N> -scale-to <box> -cropbox -singlefile <abs.pdf> <tmp-prefix>

# 需要固定 DPI（例如 level 0 = 150 dpi）時
pdftoppm -f <N> -l <N> -r <dpi> -cropbox -singlefile <abs.pdf> <tmp-prefix>
```

- `-singlefile`：原始碼只有在 `lastPage < 1` 時把它設成 `firstPage`（`pdftoppm.cc:512-513`），所以 `-f 3 -singlefile` 會輸出**第 3 頁**、檔名不加頁碼。man page 寫「Writes only the first page」是不精確的敘述；實測 `-f 3 -singlefile` 與 `-f 3 -l 3 -singlefile` 的 md5 相同。
- **副檔名由程式加**：`-singlefile` 時 `sprintf("%s.%s", prefix, ext)`（`pdftoppm.cc:679-690`）。前綴自己帶副檔名會多一層：`-png` 加前綴 `x.png` 得到 `x.png.png`（實測）、PPM 加 `x.ppm` 得到 `x.ppm.ppm`。前綴**不要**帶副檔名。
- 不用 `-singlefile` 時檔名是 `<prefix>-<N>.ppm`，`N` 補零到「總頁數位數」（12 頁 → `-03.ppm`，500 頁 → `-003.ppm`；`pdftoppm.cc:618`）。本專案一律用 `-singlefile`，所以不依賴這個規則。
- 路徑用**絕對路徑**（開頭 `/`），不會被 `parseArgs` 當成選項；`--` 分隔符也有效（實測 exit 0）。**不經 shell**，檔案名含空白／引號都安全。
- 輸出一定寫檔（本專案給 prefix）；不給 prefix 時會寫 stdout（實測可運作，但 stderr／進度與大檔不好處理，不建議）。

### 3.2 `-r` 與 `-scale-to` 的差異

| 參數 | 語意 | 何時用 |
| --- | --- | --- |
| `-r <dpi>` | 固定 DPI；輸出 px ＝ `ceil(pt × dpi / 72)`，**每頁可能不同尺寸** | level 0（固定 150 dpi）、Actual Size、需要像素密度一致時 |
| `-scale-to <N>` | 「長邊 ≤ N」，短邊依比例（man page 原文；source `pdftoppm.cc:639-649`） | **fit／縮圖**；正好對應 `RenderRequest.max_dimension` |
| `-scale-to-x N`／`-scale-to-y N` | 單軸；另一軸給 `-1` 表示依比例 | 特殊版面（本專案用不到） |

實測等價：A4 `-r 150` 與 `-scale-to 1754` 都是 1241×1754（`150 × 841.89 / 72 ≒ 1754`）。`-scale-to 256` → 182×256。
建議映射：`max_dimension = Some(n)` → `-scale-to n`；`None` → `-r <level dpi>`（level 政策見 §8 的 §3.2 delta）。

邊界：`-scale-to 0` 與 `-r 0` 都**不會報錯**，會退回預設 150 dpi（實測 1241×1754、exit 0）→ app 端要把 0 視為設定錯誤，不能讓它靜默變成 6.5 MB 的 render。

### 3.3 輸出格式：PPM vs JPEG vs PNG（重要）

同一頁、同一解析度，只換輸出格式（A4 文字＋向量；CPU 最小值）：

| 格式 | 150 dpi | 300 dpi | 256 px 縮圖 | 備註 |
| --- | --- | --- | --- | --- |
| **PPM（預設）** | **28.4 ms／6.53 MB** | **59.6 ms／26.1 MB** | **12.6 ms／140 KB** | 無損、RGB8、無 alpha、header `P6\n<w> <h>\n255\n`（`\n` 是換行；實測 `P6│1241 1754│255│`） |
| JPEG q90 | 29.5–31.6 ms／460 KB | 99 ms／1.17 MB | 12.6 ms／12.4 KB | 有損、**4:2:0**（SOF0 實測 2×2）、無 alpha |
| JPEG 預設（q75） | 29.8 ms／321 KB | — | — | libjpeg 預設值（`goo/JpegWriter.cc:62`、`goo/JpegWriter.cc:145`） |
| PNG | **331–515 ms**／510 KB | **1.25 s**／906 KB | 15 ms／3.8 KB | 無損，但 `Z_BEST_COMPRESSION`（`goo/PNGWriter.cc:123`） |

- **PNG 慢一個數量級而檔案沒有比較小**（文字頁 JPEG q90 460 KB < PNG 510 KB）。ADR-0003 寫「代價是每頁多一次 process 與 PNG roundtrip」——那個「PNG roundtrip」的假設要改成 PPM（或 JPEG）。
- **PPM 在 150 dpi 比 JPEG 還快**，300 dpi 快 40%，而且無損 → 工程判斷：**預設用 PPM**；唯一成本是暫存檔 6.5 MB/頁（300 dpi 26 MB），在 SSD 上寫入＋讀取（page cache）遠低於 render 本身。
- 若 D2 偏好小暫存檔，`-jpeg -jpegopt quality=90` 是同速的替代（150 dpi），但**有損且 4:2:0**：彩色細字邊緣會有色度誤差。**不要用 `-png`**。
- 三者都是 RGB8、**沒有 alpha**（紙是白的；`pdftoppm` 用 `splashModeRGB8`，`pdftoppm.cc:600`）；`image` 端組 `Frame` 時 alpha 一律補 255。

### 3.4 尺寸與 render 成本的縮放

| 案例 | 像素 | 輸出 | CPU |
| --- | --- | --- | --- |
| A4 @72 dpi | 596×842 | — | 24.5 ms（JPEG q90） |
| A4 @110 dpi | 910×1287 | — | 30.1 ms（JPEG q90） |
| A4 @150 dpi | **1241×1754** | 6.53 MB（PPM） | **28.4 ms** |
| A4 @300 dpi | 2481×3508 | 26.1 MB（PPM） | **59.6 ms** |
| 縮圖 256 | 182×256 | 140 KB（PPM） | 12.6 ms |

成本 ≈ 固定 12–18 ms（spawn＋libpoppler 載入＋Splash 初始化）＋像素量成正比；150→300 dpi 的斜率約 4.8 ms/MP。啟動單獨量測 `pdftoppm -v` 是 5.7–5.9 ms CPU。

**掃描頁**（內嵌 DCTDecode JPEG 的 A4，模擬掃描文件）：PPM 53 ms、JPEG q90 54 ms、PNG 763 ms（PNG 那次量測負載較高，比例與向量頁一致）→ 圖檔頁比向量頁貴約 2 倍，但仍在同一個數量級。

### 3.5 頁索引成本

500 頁文件：第 1 頁 31.6 ms、第 250 頁 32.7 ms（jpeg q90）→ **頁碼不影響成本**；每頁都是一次獨立 process，重新解析 xref。

### 3.6 旋轉與 CropBox（會影響 `SourceMeta.size`）

- **`/Rotate` 已烘進像素**：`/Rotate 90` 的 A4 用 `-r 150` 輸出 **1754×1241**（軸已交換）。所以對 PDF 而言 `Frame.orientation` 永遠是 `Normal`，不要把 `Page rot` 再交給 orientation 管線。
- **`pdfinfo` 的 `Page size` 是 CropBox**（`pdfinfo.cc:836`），`pdftoppm` 預設用 **MediaBox**（`!useCropBox` 傳給 `displayPageSlice`）。同一份檔實測：`pdfinfo` 說 495×742 pt（CropBox），`pdftoppm -r 150` 給 1241×1754（MediaBox），加 `-cropbox` 才給 1032×1546。
- **建議一律 `-cropbox`**：這樣 render 結果與 `pdfinfo` 的 `Page size`、以及一般 PDF 檢視器的顯示範圍一致；`-scale-to` 也會以 CropBox 為基準（實測 `-scale-to 1754 -cropbox` → 1171×1754）。
- 頁面 `/MediaBox` 是 `[0 0 0 0]` 或缺 `MediaBox` 時，poppler 會 fallback 成 Letter 612×792 並正常 render（exit 0）→ app 不需要特判「0×0 頁」。

### 3.7 資源

| 案例 | child RSS（`/usr/bin/time -v`） |
| --- | --- |
| A4 150 dpi（PNG／JPEG） | 29.8–30.0 MB |
| A4 300 dpi PNG | 55.2 MB |
| 500 頁文件第 250 頁 | 30.3 MB |

加上 app 端：PPM 解析後 RGBA 8.7 MB（150 dpi）／34.8 MB（300 dpi），PPM 讀取緩衝 6.5／26 MB（可串流轉換，不需整份留在記憶體）。

---

## 4. 換頁 ≤1.5 s、prefetch、page cache、decode 預算

### 4.1 端到端估算

| 路徑 | 估算 |
| --- | --- |
| PPM 150 dpi | render 28 ms ＋ 讀 6.53 MB（page cache，約 3–6 ms）＋ RGB→RGBA 約 4 ms ≈ **40–60 ms** |
| JPEG q90 150 dpi | render 30 ms ＋ 讀 460 KB ＋ `image`/`zune-jpeg` decode 2.17 MP（依 §4.5 的 24 MP 縮圖 58.8 ms baseline 推估 5–10 ms）≈ **45–60 ms** |
| PPM 300 dpi | 59.6 ms ＋ 讀 26 MB ＋ 轉換 34.8 MB ≈ **110–150 ms** |

→ 對「換頁 ≤1.5 s」（§4.5）有 **10–25 倍**餘裕，而且連 300 dpi 都還在 150 ms 內。**工程判斷：v1.1 不需要 prefetch**；相鄰頁預取只為了「按鍵瞬間」的體感，代價是 28 ms CPU／6.5 MB 磁碟／8.7 MB 記憶體。
若要留餘地，建議條文寫「預取為選配，最多 ±1 頁，只在 idle >300 ms 時排（同 §3.3 的一般預載），換頁即作廢」——不要預設開啟。

### 4.2 page cache 上限

- 一頁 150 dpi RGBA ＝ 1241×1754×4 ＝ **8.7 MB**；300 dpi ＝ **34.8 MB**。
- 建議：**PDF page cache ≤64 MB**（byte-LRU），只保留 current ±1；換檔／關檔清空。64 MB 在 150 dpi 是 7 頁、300 dpi 只有 1–2 頁，所以實務上「current ±1」在 150 dpi 是 26 MB，安全；若使用者停在 300 dpi，快取自然只留 current，仍不超上限。
- 這 64 MB **是 1.5 GB decoded 預算的子集**，不是另一個獨立預算：§3.4 的 1.5 GB 上限寫的是「decoded bytes」，PDF 的 render 結果就是 decoded bytes；另立一套會出現「兩邊各自沒爆、總和爆掉」。建議條文：「PDF page cache 計入 §3.4 的 1.5 GB decoded；其中 page cache 本身 ≤64 MB。」
- 換頁時舊頁不清（讓「上一頁」瞬間），由 LRU 淘汰；`Generation++`（換檔）時全清。

### 4.3 prefetch 與並行度

- Decode lane ×1 代表「一次一頁」，sequential 換頁就是 40–60 ms。實測 4 個 render 並行 wall 48 ms（vs 單一 30 ms，12 核）→ process 並行效率很好，但**沒有必要**：1.5 s 目標不需要，還要多一套取消／清理邏輯。
- 縮圖走 **Thumbnail lane ×2**（§3.3），所以最壞同時有 1（換頁）＋2（縮圖）＝**3 個 `pdftoppm`**；每個約 30 MB RSS，峰值 90 MB，可接受。若要更保守，限制「全域 pdftoppm ≤2」（工程判斷，D2 可定）。

---

## 5. 子行程規則：可貼進 §3.7 的參數

§3.7 已定「固定 argv、timeout、stderr 尾巴 4 KB、一定 wait、每頁一次 process、換頁 ≤1.5 s」。以下是 PDF 的具體值：

### 5.1 argv（兩條，固定順序）

```text
pdfinfo <abs.pdf>

pdftoppm -f <N> -l <N> -scale-to <box> -cropbox -singlefile <abs.pdf> <tmp-prefix>
pdftoppm -f <N> -l <N> -r <dpi>   -cropbox -singlefile <abs.pdf> <tmp-prefix>
```

- 不經 shell、不加 `-q`、不加 `-progress`、不加 `-hide-annotations`（預設顯示註解，與一般檢視器一致）。
- `cwd` ＝暫存目錄；`stdout` ＝null；`stderr` ＝piped（見 5.3）。

### 5.2 環境變數

`env_clear()` 後只給：

| 變數 | 值 | 理由 |
| --- | --- | --- |
| `PATH` | `/usr/bin:/bin` | 一般情形直接給絕對路徑，這個是保險 |
| `LC_ALL` | `C` | stderr／數字格式固定；poppler 訊息本來就沒翻譯（`Error.cc:74`，`LANG=zh_TW` 實測仍英文） |
| `HOME` | 使用者 home | fontconfig cache；**實測最小環境（只有 `PATH`＋`LD_LIBRARY_PATH`、沒有 HOME）也能 render**（exit 0、stderr 空），所以非必要，但給著較穩 |

不要傳 `LD_LIBRARY_PATH`、不要把 app 的環境整包繼承（避免 `PDFTOTEXT_*` 之類的意外）。

### 5.3 timeout、kill、stderr、殭屍

| 項目 | 參數 | 依據 |
| --- | --- | --- |
| `pdfinfo` timeout | **5 s** | §3.7 已定；實測 7 ms |
| 每頁 render timeout | **10 s** | §3.7 已定；實測最慢 1.25 s（300 dpi PNG），PPM 300 dpi 60 ms、150 dpi 28 ms，>8 倍餘裕 |
| 逾時處理 | `child.kill()`（SIGKILL）→ 無條件 `wait()`；`kill` 回 `ESRCH` 也要 `wait` | 殭屍；§3.7 |
| stderr | 獨立 thread 持續 drain，只留**尾巴 4096 bytes**；同時寫 log 與 `External.stderr_tail` | §3.7／§5.8；避免 pipe（64 KB）塞住造成 deadlock |
| stdout | `Stdio::null()` | 一律給 prefix，不需要 stdout |
| 關窗 | 先 kill 所有 child 再 wait，之後才結束 Session | §3.7「關窗時 kill 所有子行程」 |
| 成功判定 | **只看 exit code**（0＝成功），stderr 僅供 log／分類輔助 | 正常檔也可能有 Syntax Warning |

**不要加 `-q`**：`-q` 會 `globalParams->setErrQuiet(true)`（`pdftoppm.cc:483-484`），實測錯誤訊息全消失（`corrupt.pdf` 的 stderr 變空），`External` 就沒有尾巴可留。

### 5.4 暫存檔與清理

- 路徑：`<XDG_CACHE_HOME>/image-viewer/tmp/pdf-<gen>-<page>-<nonce>`，**不帶副檔名**；`pdftoppm` 會加 `.ppm`。
- 讀完立刻刪；**所有錯誤／逾時路徑也要刪 `<prefix>.ppm`**（`savePageSlice` 是先 render 再開檔寫入——`pdftoppm.cc:282-338`——所以 render 中被 kill 通常沒檔，寫檔中被 kill 會留半檔）。
- 同一時間多個 render（換頁＋2 個縮圖）必須用不同 prefix；不要用「檔名+頁碼」當 prefix（`-singlefile` 會忽略頁碼，反而容易撞名）。

### 5.5 頁索引驗證

- app 先驗證 `1 <= N <= frame_count`（來自 `Pages:`）；`-l` 會被靜默 clamp（`pdftoppm.cc:515-516`；1 頁文件 `-l 5` 實測 exit 0、正常輸出），但 `-f 9` 會 exit 99。
- 因此「頁索引越界」不是使用者可見錯誤，而是 app 內部不一致 → `Internal`＋log；UI 的 `下一頁` 在最後一頁停用。
- exit 99 同時用於「參數錯」與「頁範圍錯」（`kOtherError = 99`，`pdftoppm.cc:214`），app 不要用 99 回推原因，一律 `External`＋stderr 尾巴。

---

## 6. PDF 縮圖

- 指令：`pdftoppm -f 1 -l 1 -scale-to 256 -singlefile <abs.pdf> <tmp-prefix>`（PPM），或加 `-jpeg -jpegopt quality=85` 取得 12.4 KB 小檔。
- 每檔成本（含 process 啟動、解析、render 到 256 px）：

| 量測 | 每檔 CPU | 每檔 wall（load 2–3） |
| --- | --- | --- |
| 100 個 PDF，PPM 縮圖 | **13.1 ms** | 13.7 ms |
| 單檔 JPEG q85 縮圖（對照） | 12.6 ms | 12.9–13.3 ms |
| 100 個 PDF，PNG 縮圖 | 15.1 ms | 15.7 ms |
| 100 個 PDF，只跑 `pdfinfo` | 6.8 ms | 7.1 ms |

- 100 個 PDF 的目錄：序列 **1.36 s（PPM）**；Thumbnail lane ×2 → 約 0.7 s；首屏 12 張約 80–160 ms。對照 §4.3「未命中 ≤300 ms、首屏 12 張 ≤2 s」→ **可接受，還有 5 倍以上餘裕**。
- 成本結構：spawn＋`pdfinfo` 級解析約 6–7 ms、render 到 256 約 6 ms；再更大的 PDF（500 頁）也只多零點幾 ms。
- **快取 key 不需要頁號**：縮圖固定第 1 頁（`-f 1`），`ThumbKey{path, px, mtime, size, schema}` 已足夠。`schema` 在「render 配方」變更時 bump（例如 PPM→JPEG、DPI 改動、poppler 大版），不是每頁。若未來做「用某頁當縮圖」，才需要把 `page` 加進 key。
- 縮圖輸出仍走 v1 的 256 px WebP lossless 快取（§3.5），PDF 只是 decode 來源不同；negative cache 不寫磁碟（同 v1）。

---

## 7. 錯誤分類對照（`ViewerError`）

| 情境 | 實測 exit／stderr | 分類 | 理由 |
| --- | --- | --- | --- |
| 缺 `pdftoppm` | spawn `ENOENT` | `Unavailable { component: "poppler-utils" }` | §5.8「有 Decoder 但缺系統元件」＋安裝提示 |
| 加密，需密碼 | **1**／`Command Line Error: Incorrect password` | `Unsupported { format: Pdf, detail: "encrypted" }` | 是 PDF 的變體，不是壞檔；v1.1 沒有密碼輸入（§10.3） |
| 加密，但 user 密碼為空 | 0 | 正常 | 實測可讀（常見的「只鎖權限」PDF） |
| 損壞／截斷／非 PDF | **1**／`Couldn't find trailer dictionary`、`Couldn't read xref table`、`May not be a PDF file` | `Corrupt` | §5.8 |
| **0 頁** | **99**／`Invalid page count 0` | `Corrupt` | poppler 視為 syntax error，不是合法空文件 |
| `/Count` 不實 | **99**／`Page count (N) larger than number of objects (M)` | `Corrupt` | 同上 |
| render 逾時 | killed，`status = None` | `External`（＋F4 行為） | §3.7／§5.8 |
| render 其他非零（含 99） | 1／99＋stderr | `External { tool: "pdftoppm", status, stderr_tail }` | §5.8 |
| 寫暫存檔失敗（磁碟滿／不可寫） | **1**／`Could not write image to <path>; exiting` | `External`（log 註明是寫檔） | 分類上仍是子行程失敗；若要更好，log 標 `Io` 細節 |
| 頁索引越界 | **99**／`Wrong page range given: the first page (9) can not be after the last page (1).` | `Internal` | app 先驗證；不該發生 |
| 缺字型／註解渲染警告 | 0 | 正常顯示 | stderr 只進 log |
| 頁面過大（例如 200 cm 海報） | 端看 render 時間 | 用 `-scale-to` 上限避免；真的超時 → `External` | 見 §8 的 pixel cap |

banner 文案沿用 §5.8 的六類；新增的只有：
- `Unsupported`：第一行「無法開啟 `<檔名>`：不支援的 PDF 變體（`encrypted`）。」第二行「此版本不支援需要密碼的 PDF。」
- `Unavailable`：第一行「無法開啟 `<檔名>`：缺少 `poppler-utils`。」第二行「請安裝 `poppler-utils` 後再試。」

---

## 8. 給 D2 的可貼 delta

以下條文只寫差異，章節號對應 `docs/spec/v1.md`。

### §3.2 契約

- `SourceMeta`（PDF）：`format = Pdf`、`frame_count = Pages`、`delays = []`、`orientation = Normal`、`capabilities = { scalable_render: true, animation: false, multi_page: true, editable: false }`、`size =` 第 1 頁 CropBox 在 **150 dpi** 的像素（`ceil(pt × 150 / 72)`，`Page rot` 90/270 時換軸；A4 → 1241×1754）。
- `RenderRequest.max_dimension = Some(n)` → `-scale-to n`；`None` → `-r <dpi>`，dpi 由 level 政策決定（建議 level 0 ＝ 150 dpi，上限 300 dpi 或長邊 4096 px，取先到者）。
- `ThumbKey` 不變（不含頁號）。
- 新增 `Command::PagePrev`／`PageNext`（不重用 `Prev`／`Next`），`Command::ALL` 17 → 19。

### §3.7 子行程規則（PDF 具體化）

- `pdfinfo` 5 s、單頁 render 10 s；逾時 SIGKILL＋`wait`。
- stderr 尾巴 4 KB；不加 `-q`；`LC_ALL=C`；`stdout = null`。
- render 一律 `-cropbox -singlefile`，輸出 PPM（預設）；若偏好小暫存檔，替代是 `-jpeg -jpegopt quality=90`；**不用 `-png`**。
- 暫存 `<cache>/tmp/pdf-<gen>-<page>-<nonce>`，不帶副檔名；成功／失敗／逾時都刪。
- 並行：Decode lane ×1 一次一個；Thumbnail lane ×2 各自一個；全域 ≤3 個 `pdftoppm`。
- 頁索引由 app 驗證；exit 99 不當成使用者錯誤。

### §4.2 格式矩陣（PDF 列）

| 類別 | 格式 | Tier | 授權 | 取得方式 | v1.1 | 完成定義 |
| --- | --- | --- | --- | --- | --- | --- |
| 重量級 | PDF（`pdftoppm`／`pdfinfo`） | T3 | GPL-2.0 | 子行程（poppler-utils） | ● 可看＋可換頁 | 每頁一次 process；timeout 10 s／5 s；stderr 4 KB；`-cropbox`；換頁 ≤1.5 s；`Pages:` 決定 `frame_count` |

### §4.3 功能

- PDF 換頁列：`上一頁`／`下一頁`；狀態列頁碼 `第 N／M 頁`；換頁 ≤1.5 s（實測 40–150 ms）；不重用「上一張／下一張」。
- **Command 集**：v1.1 → **19**。

### §4.5 效能

- v1.1 baseline（2026-12-10，WSL2／12 執行緒、load 2.2，非 gate）：A4 150 dpi 單頁 **28 ms**（PPM）／30 ms（JPEG q90）；300 dpi 60 ms（PPM）；縮圖 256 **12.6 ms/檔**；`pdfinfo` 7 ms；換頁端到端 40–60 ms。**PNG 不要列入 baseline。**

### §4.6 外部依賴

- poppler-utils：執行期子行程、無編譯期依賴；以 `pdftoppm -v`（stderr、exit 0）探測；缺 → `Unavailable`。
- Ubuntu 26.04：`poppler-utils` 26.01.0-2ubuntu0.3（含 `libpoppler156`，同版綁定）。**不設版本下限**；用到的旗標最年輕 0.17.0（`-singlefile`），`-jpegopt` 需 0.58.0。
- GPL-2.0 的結論不變（個人使用、不散布）。

### §5.8 錯誤

- 加密 → `Unsupported`（detail `encrypted`）；0 頁／`/Count` 不實 → `Corrupt`；缺工具 → `Unavailable`；逾時與其他非零 → `External`；頁索引越界 → `Internal`（見 §7）。
- 技術細節（exit code、stderr 尾巴 4 KB、版本）只進 log。

### §10.3 延後

- PDF 密碼輸入（加密檔）。
- 跳頁／頁碼輸入框（D2 再定；`Pages:` 已提供資料）。
- PDF 的 **Actual Size／Tile** 路徑（v1.1 只保證 fit；若要做，用 `-scale-to`＋`-x/-y/-W/-H` 或 300 dpi 整頁再切）。
- PDF 單頁匯出（原就延後）。

### ADR-0003 修正

「代價是每頁多一次 process 與 PNG roundtrip」→「每頁多一次 process 與影像檔 roundtrip（PPM；PNG 因 `Z_BEST_COMPRESSION` 慢 11–21 倍，不用）」。
新風險：GPL-2 執行期依賴、加密 PDF 不支援、大頁面需要 pixel cap（`-scale-to` 上限 4096 長邊，工程判斷）。

---

## 9. 待確認／未驗證（誠實清單）

1. **#24 完成後要複驗**：`command -v pdftoppm pdfinfo` 指到 `/usr/bin`、版本 `26.01.0`、且不需要 `LD_LIBRARY_PATH`。本次量測是解包同一批 `.deb` binary，功能等價但非系統安裝。
2. **真實世界 PDF 未測**：fixture 是自制（文字＋向量、內嵌 JPEG 掃描頁、加密、損壞、0 頁、`/Count` 不實、`/Rotate 90`、CropBox）。CJK 字型、透明度、大型掃描、特殊 filter 的 render 時間只會更高；10 s timeout 的餘裕要在真 fixtures 上複驗。
3. **app 端成本是估算**：PPM 讀取＋RGB→RGBA、JPEG decode 沒有在 app 內實測；換頁端到端 40–60 ms 是「render 實測＋估計」。接上 Decode lane 後要用 `cargo xtask bench` 回填。
4. **Actual Size／Tile 對 PDF 的行為未定**（D2）；目前只量了 fit／縮圖路徑。
5. **Windows 測試建置沒有 poppler**（`/mnt/c` 唯讀、無安裝）→ PDF 在 Windows 是 `Unavailable`；D4 要決定是否列為已知限制。
6. **大量頁數（>10k）** 未測；`/Count` 驗證行為已從原始碼確認，但沒有真的 10k 頁 fixture。
7. **列印／複製權限** 不處理：poppler 不強制 `okToPrint`，本專案也照樣 render（個人使用）。
8. **`-cropbox` 的既有 PDF 相容性**：CropBox 大於 MediaBox 或負座標的檔案未測。

---

## 10. 來源

**poppler 原始碼（tag `poppler-26.01.0`）**
- `pdftoppm`：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc>
  - `kOtherError = 99`：[L214](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L214)
  - `ceil(pg_w)`（輸出 px 進位）：[L285](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L285)
  - `-progress` 輸出格式：[L337](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L337)
  - `!doc->isOk() → 1`：[L504](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L504)
  - `-singlefile` 頁範圍：[L512](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L512)
  - 頁範圍錯誤（exit 99）：[L519](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L519)
  - 檔名／補零規則：[L618](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L618)
  - `-scale-to` 換算：[L639](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L639)
  - `-q` → `setErrQuiet`：[L483](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L483)
  - RGB8 輸出模式：[L600](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.cc#L600)
- `pdfinfo`：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.cc>
  - `Pages:`：[L803](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.cc#L803)
  - `Page size` 用 CropBox：[L836](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.cc#L836)
  - `exitCode = 99`：[L925](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.cc#L925)
  - `!doc->isOk() → 1`：[L984](https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.cc#L984)
- `Catalog` 頁數驗證：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/poppler/Catalog.cc#L891>
- `error()` 直寫 stderr：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/poppler/Error.cc#L74>
- PNG `Z_BEST_COMPRESSION`：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/goo/PNGWriter.cc#L123>
- JPEG 預設品質：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/goo/JpegWriter.cc#L62>、`jpeg_set_quality` <https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/goo/JpegWriter.cc#L145>
- `SplashBitmap` JPEG 參數：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/splash/SplashBitmap.cc#L355>

**文件與套件**
- man page：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdftoppm.1>、<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/utils/pdfinfo.1>
- `NEWS`（旗標引進版本）：<https://gitlab.freedesktop.org/poppler/poppler/-/blob/poppler-26.01.0/NEWS>
- tags：<https://gitlab.freedesktop.org/poppler/poppler/-/tags>
- Ubuntu 套件：<https://packages.ubuntu.com/resolute/poppler-utils>、<https://launchpad.net/ubuntu/+source/poppler>
- `pdftoppm --help`／`pdfinfo --help`（26.01.0 實機輸出）

**repo**
- `docs/spec/v1.md` §3.2／§3.3／§3.7／§4.2／§4.3／§4.5／§4.6／§5.8／§10.3
- 量測腳本與 fixtures（scratch、不進版控）：`.worktrees/_scratch/research-pdf/` 的 `bench.py`、`bench3.py`、`bench4.py`、`bench5.py`、`fixtures/`、`measure*.json`
- ADR [0003](../adr/0003-pdf-via-pdftoppm-subprocess.md)、`GLOSSARY.md`（**Page**）
