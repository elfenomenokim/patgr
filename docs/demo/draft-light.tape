# From the repo root: vhs-safe docs/demo/draft-light.tape
# Put patgr, jq and rg on PATH, install Noto Sans Mono CJK KR, and set PATGR_DEMO_CASE
# to the completed invented plant-pot case from docs/draft-quick-start.md.
# Record only demo data. The tape uses a new temporary copy of idea.txt and case.json.
Output docs/demo/draft-light.gif
Set Shell bash
Set Theme "Catppuccin Latte"
Set FontFamily "Noto Sans Mono CJK KR"
Set FontSize 20
Set Width 1120
Set Height 500
Set Padding 40
Set WindowBar Colorful
Set TypingSpeed 13ms
Set Framerate 20
Hide
Type `export PS1='$ '; cd "$(mktemp -d)" && mkdir case && cp "$PATGR_DEMO_CASE"/{idea.txt,case.json} case/ && patgr draft render case --out output > /dev/null && clear`
Enter
Sleep 700ms
Show
Type `patgr draft status case | jq -c '.record.steps[-1]'`
Enter
Sleep 1900ms
Type `rg -N -m 2 '^(- 가장 가까운 비교 문헌:|- 남은 차이:)' output/검토.md`
Enter
Sleep 3100ms
Type `patgr draft render case --out output | jq -c '{ok}'`
Enter
Sleep 1800ms
Type `rg -N -A2 '【청구항 1】' output/명세서.md`
Enter
Sleep 7200ms
