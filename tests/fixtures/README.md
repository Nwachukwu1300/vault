# Test fixtures

Real files indexed by `search::tests::fixtures_end_to_end` (in `src-tauri/src/search.rs`). The test copies every file here except this README into a temp folder, indexes it with the real models and checks that known queries find the right file in the top 3.

None of the text files mention "team" or "dinner", so the photo can only be found by meaning.

| File | What it is | Source and licence |
|---|---|---|
| `lighthouse_log.pdf` | 13-page logbook. "copper weathervane" appears only on page 12. | Generated here (see below). No third-party content. |
| `garden_plan.docx` | Short spring garden plan. Used for the exact filename query. | Generated here with macOS `textutil`. |
| `bike_repair.md` | Bike repair note. Used for the keyword query "derailleur". | Written by hand. |
| `IMG_4821.jpg` | Five people eating a meal at a table. Used for the meaning query "team dinner". | "Family eating meal", National Cancer Institute (NCI Visuals Online, ID 2716), 1995. Public domain as a work of the US National Institutes of Health. https://commons.wikimedia.org/wiki/File:Family_eating_meal.jpg . Scaled to 1024 px wide with EXIF removed. |
| `voice_memo.m4a` | 5 s spoken reminder, LC-AAC. Says "Water the orchids on the windowsill". | Generated with macOS `say` (synthetic voice). |
| `voice_memo.ogg` | The same reminder as Ogg Vorbis, for `decode_audio_reads_new_formats` (afconvert can't write Ogg, so it is committed). FLAC, AIFF and HE-AAC copies are made with `afconvert` when the test runs. | Converted here with `ffmpeg` (see below). |
| `screenshot_0914.png` | A screenshot of meeting notes: "The saffron delivery van arrives every Tuesday." Pixels only, read by OCR. | Rendered here with `cupsfilter` and `qlmanage`. |
| `scanned_letter.pdf` | Two-page letter. Page 1 has a text layer; page 2 is a scanned image only, saying "Please return the brass telescope to the museum archive". | Generated here with `cupsfilter`, `qlmanage`, `sips` and macOS's built-in PDF join tool. |
| `cardamom_buns.html` | A recipe page with unclosed `<p>` and `<li>` tags and HTML entities. "zephyrmarmot" appears only in its `<script>`, so a keyword hit on it means script text was indexed. | Written by hand. |
| `orders.csv` | A five-row orders table. Used for the query "Fennel & Thyme ceramic mugs". | Written by hand. |
| `pottery_clip.mp4` | 5 s H.264 + LC-AAC video, plain blue picture with narration "Today we glaze the blue vases". | Generated with macOS `say` and `ffmpeg`. |

## How they were made

```sh
# PDF: 13 pages of text separated by form feeds, rendered by macOS's CUPS text filter.
# (The page text is in lighthouse_log.txt, written by a short script; page 12 holds the weathervane line.)
cupsfilter -m application/pdf lighthouse_log.txt > lighthouse_log.pdf

textutil -convert docx -output garden_plan.docx garden_plan.txt

say -o voice_memo.m4a --data-format aac \
  "Reminder for Friday. Water the orchids on the windowsill before you leave for the airport."

say -o narration.aiff "Welcome back to the studio. Today we glaze the blue vases and load them into the kiln."
ffmpeg -f lavfi -i color=c=steelblue:s=320x240:r=10 -i narration.aiff -shortest \
  -c:v libx264 -crf 35 -pix_fmt yuv420p -c:a aac -b:a 48k -ar 22050 pottery_clip.mp4

# Screenshot: a text page rendered to PNG, cropped to the text.
printf 'MEETING NOTES\n\nThe saffron delivery van arrives every Tuesday.\nRemember to label the walnut shelves.\n' > notes.txt
cupsfilter -m application/pdf notes.txt > notes.pdf
qlmanage -t -s 1400 -o . notes.pdf
ffmpeg -i notes.pdf.png -vf crop=700:150:0:0 screenshot_0914.png

# Scanned letter: page 1 is real text, page 2 is a JPEG wrapped in a PDF (no text layer).
cupsfilter -m application/pdf p1.txt > p1.pdf
cupsfilter -m application/pdf p2.txt > p2.pdf
qlmanage -t -s 1400 -o . p2.pdf
sips -s format jpeg -s formatOptions 60 p2.pdf.png --out p2.jpg
sips -s format pdf p2.jpg --out p2_scan.pdf
"/System/Library/Automator/Combine PDF Pages.action/Contents/MacOS/join" -o scanned_letter.pdf p1.pdf p2_scan.pdf

curl -L -o family.jpg https://upload.wikimedia.org/wikipedia/commons/f/fa/Family_eating_meal.jpg
ffmpeg -i family.jpg -vf scale=1024:-2 -map_metadata -1 -q:v 5 IMG_4821.jpg
# voice_memo.ogg: ffmpeg's built-in Vorbis encoder needs two channels
ffmpeg -i voice_memo.m4a -c:a vorbis -strict -2 -ac 2 voice_memo.ogg
```
