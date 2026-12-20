# Re-record from the repository root: vhs docs/demo/light.tape
# Needs patgr and jq on PATH and the US indexes installed (patgr index fetch); writes only to /tmp/patgr-demo.
Output docs/demo/light.gif
Set Shell bash
Set Theme "Catppuccin Latte"
Set FontSize 18
Set Width 1200
Set Height 480
Set WindowBar Colorful
Set TypingSpeed 22ms
Hide
Type "export PS1='$ ' && rm -rf /tmp/patgr-demo && mkdir -p /tmp/patgr-demo && cd /tmp/patgr-demo"
Enter
Type "echo 'A plant pot comprising a water reservoir, a soil moisture sensor, and a pump that waters the soil when the sensor reads dry.' > idea.txt"
Enter
Type "clear"
Enter
Sleep 700ms
Show
Type "fold -s -w 90 idea.txt"
Enter
Sleep 1s
Type "patgr check --idea idea.txt --date 2020-01-01 --top 3 --out chart.json | jq .record.verdict"
Sleep 300ms
Enter
Sleep 2s
Type "jq -r '.evidence[] | [.element, .reference, .status, .quote[:62]] | @tsv' chart.json"
Sleep 300ms
Enter
Sleep 2s
Type "patgr check verify chart.json --offline | jq -c '.record | {verified, verified_quotes}'"
Sleep 300ms
Enter
Sleep 4s
