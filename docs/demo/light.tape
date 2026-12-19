# Re-record from the repository root: vhs docs/demo/light.tape
# Needs patgr on PATH, KIPRIS_API_KEY set and network access; runs in a throwaway HOME.
Output docs/demo/light.gif
Set Shell bash
Set Theme "Catppuccin Latte"
Set FontSize 18
Set Width 1200
Set Height 330
Set WindowBar Colorful
Set TypingSpeed 45ms
Hide
Type "export HOME=/tmp/patgr-demo PS1='$ ' && rm -rf /tmp/patgr-demo && mkdir -p /tmp/patgr-demo && cd /tmp/patgr-demo"
Enter
Type "clear"
Enter
Sleep 700ms
Show
Type "patgr claims US11234567B2 | jq -c '[.source[].provider, .record.claim_count]'"
Sleep 300ms
Enter
Sleep 3.5s
Type "patgr applicant 한국전자통신연구원 --rows 3 | jq -r '.items[].inventionTitle'"
Sleep 300ms
Enter
Sleep 4s
