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

curl -L -o family.jpg https://upload.wikimedia.org/wikipedia/commons/f/fa/Family_eating_meal.jpg
ffmpeg -i family.jpg -vf scale=1024:-2 -map_metadata -1 -q:v 5 IMG_4821.jpg
```
