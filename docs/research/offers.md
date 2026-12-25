# offers: what sources offer in Wayland DnD (nest "offers", 2026-12-24)
Probe: raw C client (scratchpad offers/probe.c, reads every type of one drop, then finish), page: srv.py, driver: run.py. All MEASURED unless marked.
## Chrome 159, web page drags (complete raw output)
Finding: images offer the ORIGINAL bytes (sha256 equal) as application/octet-stream;name="..."; no text/uri-list for any web drag; links offer only URL/text types.
```
### img-png
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 35B ms=2 b'http://127.0.0.1:8931/plain-pic.png'
   <text/html> 47B ms=2 b'<img src="http://127.0.0.1:8931/plain-pic.png">'
   <text/plain;charset=utf-8> 35B ms=2 b'http://127.0.0.1:8931/plain-pic.png'
   <text/plain> 35B ms=2 b'http://127.0.0.1:8931/plain-pic.png'
   <application/octet-stream;name="plain-pic.png"> 48397B ms=2 == plain-pic.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-jpg
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 69B ms=2 b'http://127.0.0.1:8931/holiday%20photo%20%C3%BCmlaut.jpg\nalt text here'
   <text/html> 87B ms=2 b'<img src="http://127.0.0.1:8931/holiday%20photo%20%C3%BCmlaut.jpg" alt="alt text here">'
   <text/plain;charset=utf-8> 55B ms=2 b'http://127.0.0.1:8931/holiday%20photo%20%C3%BCmlaut.jpg'
   <text/plain> 55B ms=2 b'http://127.0.0.1:8931/holiday%20photo%20%C3%BCmlaut.jpg'
   <application/octet-stream;name="holiday photo ümlaut.jpg"> 29344B ms=2 == holiday photo ümlaut.jpg b'\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01'
### img-noname
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 37B ms=2 b'http://127.0.0.1:8931/image/12345?x=1'
   <text/html> 49B ms=2 b'<img src="http://127.0.0.1:8931/image/12345?x=1">'
   <text/plain;charset=utf-8> 37B ms=2 b'http://127.0.0.1:8931/image/12345?x=1'
   <text/plain> 37B ms=2 b'http://127.0.0.1:8931/image/12345?x=1'
   <application/octet-stream;name="from header.png"> 48397B ms=2 == noname.src.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-linked
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 31B ms=2 b'http://127.0.0.1:8931/page.html'
   <text/html> 44B ms=2 b'<img src="http://127.0.0.1:8931/linked.png">'
   <text/plain;charset=utf-8> 31B ms=2 b'http://127.0.0.1:8931/page.html'
   <text/plain> 31B ms=2 b'http://127.0.0.1:8931/page.html'
   <application/octet-stream;name="linked.png"> 48397B ms=2 == linked.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### link-pdf
   source_actions 3, action 2 | types: 4
   <text/x-moz-url> 54B ms=2 b'http://127.0.0.1:8931/doc%20file.pdf\nPDFPDFPDFPDF link'
   <text/html> 68B ms=2 b'<a href="http://127.0.0.1:8931/doc%20file.pdf">PDFPDFPDFPDF link</a>'
   <text/plain;charset=utf-8> 36B ms=2 b'http://127.0.0.1:8931/doc%20file.pdf'
   <text/plain> 36B ms=3 b'http://127.0.0.1:8931/doc%20file.pdf'
### link-zip
   source_actions 3, action 2 | types: 4
   <text/x-moz-url> 51B ms=2 b'http://127.0.0.1:8931/archive.zip\nZIPZIPZIPZIP link'
   <text/html> 65B ms=2 b'<a href="http://127.0.0.1:8931/archive.zip">ZIPZIPZIPZIP link</a>'
   <text/plain;charset=utf-8> 33B ms=2 b'http://127.0.0.1:8931/archive.zip'
   <text/plain> 33B ms=2 b'http://127.0.0.1:8931/archive.zip'
### link-page
   source_actions 3, action 2 | types: 4
   <text/x-moz-url> 49B ms=2 b'http://127.0.0.1:8931/page.html\nPAGEPAGEPAGE link'
   <text/html> 63B ms=2 b'<a href="http://127.0.0.1:8931/page.html">PAGEPAGEPAGE link</a>'
   <text/plain;charset=utf-8> 31B ms=2 b'http://127.0.0.1:8931/page.html'
   <text/plain> 31B ms=2 b'http://127.0.0.1:8931/page.html'
### text
   source_actions 3, action 2 | types: 3
   <text/html> 562B ms=2 b'<span style="color: rgb(0, 0, 0); font-family: monospace; font-size: 16px; font-style: normal; font-variant-ligatures: normal; font-variant-caps: normal; font-weight: 400; letter-spacing: normal; orphans: 2; text-align: start; text-i
   <text/plain;charset=utf-8> 25B ms=2 b'SELECTME gr\xc3\xbc\xc3\x9fe \xe2\x82\xac text'
   <text/plain> 25B ms=2 b'SELECTME gr\xc3\xbc\xc3\x9fe \xe2\x82\xac text'
### img-data
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 1710B ms=2 b'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAMCAMAAABV0m3JAAAAIGNIUk0AAHomAACAhAAA+gAAAIDoAAB1MAAA6mAAADqYAAAXcJy6UTwAAALQUExURfHa+xkhF452NpbmYEQ5s1+zulDktPjxgBbArxdEd6TveZNUFb33WZuJkNkSXRFtySXZiQ4qKJE7OXtpkdtFEIpwQfsMc
   <text/html> 1747B ms=2 b'<img width="160" height="100" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAMCAMAAABV0m3JAAAAIGNIUk0AAHomAACAhAAA+gAAAIDoAAB1MAAA6mAAADqYAAAXcJy6UTwAAALQUExURfHa+xkhF452NpbmYEQ5s1+zulDktPjxgBbArxdEd6TveZNUFb33WZuJkNkSXRF
   <text/plain;charset=utf-8> 1710B ms=2 b'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAMCAMAAABV0m3JAAAAIGNIUk0AAHomAACAhAAA+gAAAIDoAAB1MAAA6mAAADqYAAAXcJy6UTwAAALQUExURfHa+xkhF452NpbmYEQ5s1+zulDktPjxgBbArxdEd6TveZNUFb33WZuJkNkSXRFtySXZiQ4qKJE7OXtpkdt
   <text/plain> 1710B ms=2 b'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABQAAAAMCAMAAABV0m3JAAAAIGNIUk0AAHomAACAhAAA+gAAAIDoAAB1MAAA6mAAADqYAAAXcJy6UTwAAALQUExURfHa+xkhF452NpbmYEQ5s1+zulDktPjxgBbArxdEd6TveZNUFb33WZuJkNkSXRFtySXZiQ4qKJE7OXtpkdtFEIpwQfsMcmD2q
   <application/octet-stream;name="download.png"> 1265B ms=2 == datasrc.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-cookie
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 39B ms=2 b'http://127.0.0.1:8931/cookie/secret.png'
   <text/html> 51B ms=2 b'<img src="http://127.0.0.1:8931/cookie/secret.png">'
   <text/plain;charset=utf-8> 39B ms=2 b'http://127.0.0.1:8931/cookie/secret.png'
   <text/plain> 39B ms=2 b'http://127.0.0.1:8931/cookie/secret.png'
   <application/octet-stream;name="secret.png"> 48397B ms=2 == cookie.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-quote
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 56B ms=2 b'http://127.0.0.1:8931/q/we%22ird%3B%20na%27me%5C%2Cx.png'
   <text/html> 68B ms=2 b'<img src="http://127.0.0.1:8931/q/we%22ird%3B%20na%27me%5C%2Cx.png">'
   <text/plain;charset=utf-8> 56B ms=2 b'http://127.0.0.1:8931/q/we%22ird%3B%20na%27me%5C%2Cx.png'
   <text/plain> 56B ms=2 b'http://127.0.0.1:8931/q/we%22ird%3B%20na%27me%5C%2Cx.png'
   <application/octet-stream;name="we_ird; na'me_,x.png"> 48397B ms=2 == q.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-cdquote
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 28B ms=2 b'http://127.0.0.1:8931/cdq/77'
   <text/html> 40B ms=2 b'<img src="http://127.0.0.1:8931/cdq/77">'
   <text/plain;charset=utf-8> 28B ms=2 b'http://127.0.0.1:8931/cdq/77'
   <text/plain> 28B ms=2 b'http://127.0.0.1:8931/cdq/77'
   <application/octet-stream;name="grüße _x_.png"> 48397B ms=2 == q.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
### img-big
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 34B ms=2 b'http://127.0.0.1:8931/bigphoto.jpg'
   <text/html> 71B ms=2 b'<img width="160" height="100" src="http://127.0.0.1:8931/bigphoto.jpg">'
   <text/plain;charset=utf-8> 34B ms=2 b'http://127.0.0.1:8931/bigphoto.jpg'
   <text/plain> 34B ms=2 b'http://127.0.0.1:8931/bigphoto.jpg'
   <application/octet-stream;name="bigphoto.jpg"> 24219921B ms=46 == bigphoto.jpg b'\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01'
### img-svg
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 30B ms=2 b'http://127.0.0.1:8931/icon.svg'
   <text/html> 42B ms=2 b'<img src="http://127.0.0.1:8931/icon.svg">'
   <text/plain;charset=utf-8> 30B ms=2 b'http://127.0.0.1:8931/icon.svg'
   <text/plain> 30B ms=2 b'http://127.0.0.1:8931/icon.svg'
   <application/octet-stream;name="icon.svg"> 114B ms=2 == icon.svg b'<svg xmlns="'
### img-webp
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 28B ms=2 b'http://127.0.0.1:8931/t.webp'
   <text/html> 40B ms=2 b'<img src="http://127.0.0.1:8931/t.webp">'
   <text/plain;charset=utf-8> 28B ms=2 b'http://127.0.0.1:8931/t.webp'
   <text/plain> 28B ms=2 b'http://127.0.0.1:8931/t.webp'
   <application/octet-stream;name="t.webp"> 10490B ms=2 == t.webp b'RIFF\xf2(\x00\x00WEBP'
### img-gif
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 30B ms=2 b'http://127.0.0.1:8931/anim.gif'
   <text/html> 42B ms=2 b'<img src="http://127.0.0.1:8931/anim.gif">'
   <text/plain;charset=utf-8> 30B ms=2 b'http://127.0.0.1:8931/anim.gif'
   <text/plain> 30B ms=2 b'http://127.0.0.1:8931/anim.gif'
   <application/octet-stream;name="anim.gif"> 22611B ms=2 == anim.gif b'GIF89a\xa0\x00d\x00\xf7\x00'
### img-mislabeled
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 37B ms=2 b'http://127.0.0.1:8931/wrong/photo.png'
   <text/html> 49B ms=2 b'<img src="http://127.0.0.1:8931/wrong/photo.png">'
   <text/plain;charset=utf-8> 37B ms=2 b'http://127.0.0.1:8931/wrong/photo.png'
   <text/plain> 37B ms=2 b'http://127.0.0.1:8931/wrong/photo.png'
   <application/octet-stream;name="photo.webp"> 10490B ms=2 == t.webp b'RIFF\xf2(\x00\x00WEBP'
### img-php
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 35B ms=2 b'http://127.0.0.1:8931/view.php?id=5'
   <text/html> 47B ms=2 b'<img src="http://127.0.0.1:8931/view.php?id=5">'
   <text/plain;charset=utf-8> 35B ms=2 b'http://127.0.0.1:8931/view.php?id=5'
   <text/plain> 35B ms=2 b'http://127.0.0.1:8931/view.php?id=5'
   <application/octet-stream;name="view.webp"> 10490B ms=2 == t.webp b'RIFF\xf2(\x00\x00WEBP'
### dl-attr
   source_actions 3, action 2 | types: 4
   <text/x-moz-url> 51B ms=2 b'http://127.0.0.1:8931/archive.zip\nDOWNLOADATTR link'
   <text/html> 88B ms=2 b'<a download="renamed.zip" href="http://127.0.0.1:8931/archive.zip">DOWNLOADATTR link</a>'
   <text/plain;charset=utf-8> 33B ms=2 b'http://127.0.0.1:8931/archive.zip'
   <text/plain> 33B ms=2 b'http://127.0.0.1:8931/archive.zip'
### dl-url
   source_actions 3, action 2 | types: 1
   <chromium/x-empty-drag-data> 0B ms=16 b''
### js-text
   source_actions 3, action 2 | types: 3
   <text/plain;charset=utf-8> 7B ms=2 b'card-17'
   <text/plain> 7B ms=2 b'card-17'
   <chromium/x-web-custom-data> 60B ms=2 b'8\x00\x00\x00\x01\x00\x00\x00\x14\x00\x00\x00a\x00p\x00p\x00l\x00i\x00c\x00a\x00t\x00i\x00o\x00n\x00/\x00x\x00-\x00c\x00u\x00s\x00t\x00o\x00m\x00\x02\x00\x00\x00z\x00z\x00'
### js-empty
   source_actions 3, action 2 | types: 1
   <chromium/x-web-custom-data> 60B ms=2 b'8\x00\x00\x00\x01\x00\x00\x00\x14\x00\x00\x00a\x00p\x00p\x00l\x00i\x00c\x00a\x00t\x00i\x00o\x00n\x00/\x00x\x00-\x00c\x00u\x00s\x00t\x00o\x00m\x00\x02\x00\x00\x00z\x00z\x00'
### canvas-blob
   source_actions 3, action 2 | types: 5
   <text/x-moz-url> 63B ms=2 b'blob:http://127.0.0.1:8931/d1cf1f67-15da-4b1f-8ae7-9be76aace002'
   <text/html> 110B ms=2 b'<img id="blob" width="160" height="100" src="blob:http://127.0.0.1:8931/d1cf1f67-15da-4b1f-8ae7-9be76aace002">'
   <text/plain;charset=utf-8> 63B ms=2 b'blob:http://127.0.0.1:8931/d1cf1f67-15da-4b1f-8ae7-9be76aace002'
   <text/plain> 63B ms=2 b'blob:http://127.0.0.1:8931/d1cf1f67-15da-4b1f-8ae7-9be76aace002'
   <application/octet-stream;name="d1cf1f67-15da-4b1f-8ae7-9be76aace002.png"> 48397B ms=2 == plain-pic.png b'\x89PNG\r\n\x1a\n\x00\x00\x00\r'
```
## More (MEASURED)
- Hyprland 0.57.2 always announces action 2 (MOVE) if the source supports move, whatever the target passes to set_actions (tested masks/preferred 1/1 2/2 3/1 3/2 4/4 0/0: always "source_actions 3, action 2").
- Event order on the target: DROP then LEAVE immediately: do not destroy the offer on leave after a drop.
- Reads: parallel or sequential both fine; first read after 5 s: complete data (24 MB jpg hash ok); finish after 5 s: no error and the next drag works.
- Chrome tab dragged out of a window with two tabs: source_actions 2, single type <chromium/x-window-drag>, 0 bytes.
- Chrome WAYLAND_DEBUG: Hyprland never sends wl_data_source.action to the source, only target/send/dnd_drop_performed/dnd_finished. Chrome's JS dragend dropEffect is "none" in all cases; text dragged from textarea/contenteditable is NOT removed, although the target sees action 2 (move).
- wl_data_source.dnd_drop_performed is sent only together with dnd_finished, when the target calls finish; if the target destroys the offer without finish, dnd_finished arrives too.
- Target that called accept(NULL)+set_actions(0,0): on release it gets LEAVE and no DROP; source gets target(nil) then cancelled. Clean way to refuse.
- Chrome selection of text+image: text/html, text/plain;charset=utf-8, text/plain (no file). Text selection in textarea: only the two text/plain types. Link: text/x-moz-url = UTF-8 "URL\nTitle".
- Chrome download bubble (finished download): source_actions 1 (copy only), types in order: text/uri-list (file:///.../archive%20(2).zip, no trailing CRLF), text/x-moz-url (same, UTF-8, no title), application/vnd.portal.filetransfer (22 B key), application/vnd.portal.files (22 B key).
- Tab: accepted+finished drop leaves the tab as a new detached window; refused (accept NULL) gives cancelled and also a detached window. Single-tab window: same type x-window-drag (once observed without any DnD = plain window move).
## Firefox 162 (MEASURED, native Wayland, fresh profile)
- web image: 45 offered entries (list is duplicated), source_actions 3. NO file:// temp file, NO original bytes. image/png = re-encoded RGBA PNG (16-bit no; 160x100 -> 64168 B, basically uncompressed), image/jpeg = re-encoded; image/jpg, image/gif, application/x-moz-nativeimage, application/x-moz-file-promise = 0 bytes. text/uri-list = "http://...\r\n". application/x-moz-file-promise-dest-filename = UTF-16LE file name. text/x-moz-url = UTF-16LE "URL\ntitle".
- last entry <DELETE> (GTK3) NEVER delivers EOF (8 s timeout hit every time): never read it, always have a read timeout.
- Firefox image/png is pixel-identical (magick compare AE 0 for png/svg/webp sources) but for JPEG photos it is huge: 24 MB jpg -> 48 MB PNG, 0.7 s. Name rules identical to Chrome (Content-Disposition used, " \ / -> _, extension fixed to real type); data:/blob: images -> "Untitled.png".
- linked image: text/uri-list, x-moz-url, text/plain = LINK url; application/x-moz-file-promise-url (UTF-16LE) = IMAGE url; text/html = <img src>.
- blob: image: reading text/uri-list returns 0 B and leaves an EMPTY /tmp/dnd_file[-N]/Untitled.png; only image/png is usable. That is the only case where a temp file appeared.
- link: 14 distinct types (27 entries): text/x-moz-url (UTF-16LE "URL\ntext"), _NETSCAPE_URL, text/html, text/plain..., no uri-list, no promise. text: text/_moz_htmlcontext, _moz_htmlinfo, text/html, text/plain*, UTF8_STRING, STRING. 
- tab: application/x-moz-tabbrowser-tab (0 B), text/x-moz-text-internal (UTF-16LE URL), DELETE.
- read after 5 s, finish after 5 s, parallel read, next drag afterwards: all fine.
- Firefox: textarea text dragged onto the target stays in the textarea (screenshot). Tab: accepted drop leaves the tab where it was; refused drop (accept NULL) detaches it into a new window (native behaviour).
- Firefox finished download (panel): source_actions 3; application/x-moz-file (0 B), text/uri-list "file:///...archive(1).zip\r\n" (real file, hash ok), application/x-moz-custom-clipdata, DELETE.
## folio 0.8.7 (MEASURED)
- one file, 4 selected files, folder: source_actions 1 (copy only), exactly two types: text/uri-list, application/vnd.portal.filetransfer (22 B key). uri-list: percent-encoded UTF-8 file:/// URIs, each ended by CRLF; a folder has no trailing slash. `quo"te%20#ä.txt` -> quo%22te%2520%23%C3%A4.txt.
- finish after 5 s ok, refusal ok, next drag ok, source files untouched.
## Cross-origin and early finish (MEASURED)
- image from another origin (page 127.0.0.1, image localhost): Chrome still delivers original bytes; Firefox as same-origin.
- receive(all) then finish+destroy immediately, read the pipes afterwards: Chrome delivers everything (24 MB hash ok, 81 ms); Firefox delivers 0 bytes. => read to EOF first, then finish.

- Firefox temp file /tmp/dnd_file-N (blob: drags only, 0 bytes) is deleted by the running Firefox between 3:43 and 5:35 min after the drop; stays forever if Firefox is killed.

# RULES (recommendation)
0. Decide on enter from the MIME list only (dedupe it; keep first occurrence). Refuse = accept(serial,NULL)+set_actions(0,0): target gets LEAVE, no DROP, source gets cancelled.
1. Refuse if list has chromium/x-window-drag, application/x-moz-tabbrowser-tab; or only chromium/x-empty-drag-data, chromium/x-web-custom-data, application/x-moz-custom-clipdata, DELETE.
2. text/uri-list: after reading, file:// lines -> copy the files/dirs (percent-decode bytes; CRLF or no terminator; # comments). Done.
3. application/octet-stream;name="X" -> bytes are the original file, name = X verbatim between the first `name="` and the LAST `"` (raw UTF-8, `;` and `'` can occur, `"` `\` are already `_`). basename() it anyway.
4. application/x-moz-file-promise-url present (Firefox image): name = ...-dest-filename (UTF-16LE), url = promise-url (UTF-16LE, NOT uri-list: that is the link for linked images). Read image/png too before finish. data: -> decode; http(s) -> download, accept only 200 and image content; otherwise write image/png with extension .png.
5. text/x-moz-url without 3/4 = link. Chrome UTF-8, Firefox UTF-16LE (byte 1 == 0). First line URL. Download only if response is not text/html (policy choice).
6. Else text types only -> terminal text; never read DELETE; per-read timeout 5 s.
