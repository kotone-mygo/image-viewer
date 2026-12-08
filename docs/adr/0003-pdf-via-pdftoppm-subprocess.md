# PDF 走 pdftoppm 子行程，不用 in-process pdfium

v1 的 PDF 一律用 `pdftoppm`／`pdfinfo` 子行程，不連結 pdfium。子行程能逾時、kill、收 stderr，壞檔或惡意 PDF 不會帶走整個 app，也省掉 ~20 MB `.so` 的取得與版本管理；代價是每頁多一次 process 與 PNG roundtrip。這個選擇建立在「個人使用、不散布」的前提上，所以 GPL-2.0 的 poppler-utils 可用；若未來要散布，只能留下 MIT／Apache／BSD 的元件組合，屆時再重新評估 pdfium。

## Considered Options

`pdfium-render`（研究 [#3](https://github.com/kotone-mygo/image-viewer/issues/3) 的首選）直接 render 到 buffer、比較快，但非 thread-safe、crash 會終止整個行程，binary 取得與 ABI 相容性要自己維護。
