# Draft a specification: a plant-pot example

`draft` keeps the disclosure, decisions and evidence in a local case. You or your agent write each answer; patgr checks it and renders the packet. Use a private working directory and keep it out of Git. The plant-pot example is invented for demonstration.

```sh
cat > idea.txt <<'EOF'
화분 본체, 저수조, 수분 센서, 펌프 및 급수 제어기를 포함하는 자동 급수 화분.
토양 수분의 반복 측정값으로 건조를 감지할 때 저수조의 물을 토양으로 보내는 급수 제어.
수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건.
EOF
patgr draft new --idea idea.txt --date 2020-01-01 --dir case
patgr draft next case | jq '.record | {step, output_schema}'
```

The `elements` answer can use these three lines as its quotes. For example, one item in that answer is:

```json
{"text":"연속 건조 측정값 두 번을 펌프 기동 조건으로 사용","kind":"feature","quotes":["수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건."]}
```

Save the complete array to `answer.json`. After each `put`, run `next` and save only the answer to the new packet, not the packet envelope.

```sh
patgr draft put case --step elements --file answer.json
patgr draft next case | jq .record
# Continue through search, match, difference and develop.
# After the development choice and any rematch, continue through questions, claims,
# spec, drawings and abstract.
```

In `search`, use generic terms such as `planter soil moisture pump`, or follow public citations. Record the queries and which candidates were read, kept or dropped. Keep near documents even when they are outside the US index. patgr fetches the retained publication IDs (or uses local data with `--offline`); it does not run your search for you or send the disclosure. If no comparable, dated claims are available, do not draft a claim on the assumption that nothing was found.

`develop` asks for searched technical alternatives and test plans. The inventor can confirm a candidate with `patgr draft develop case --accept D2 --note inventor.txt` or choose `--none` when no change is needed. Accepting adds elements and sends you back to `match`; a case with no supported difference after the choice produces a review only.

For `claims`, record a scope comparison as well as the Korean claims. For example, consider “watering from a moisture reading”; the plant-pot case cannot rely on that alone because `US10149442B2` claim 2 already switches on a pump below a moisture threshold. Distinguish only what the evidence supports. Leave unknown values or behaviour as questions rather than filling them in. Mark an unsolved work problem as `problem` in `elements`: it is background, not a claim feature.

Example claim form for the plant pot (not an assessment of claim scope):

```text
【청구항 1】
저수조; 수분 센서; 펌프; 및 상기 수분 센서의 연속한 두 측정값이 모두 건조 기준을 충족할 때에만 상기 펌프를 기동하는 급수 제어기를 포함하는 자동 급수 화분.

【청구항 2】
제1항에 있어서, 상기 저수조의 저수위가 검출되면 상기 급수 제어기가 상기 펌프의 기동을 금지하는 자동 급수 화분.
```

```sh
patgr draft render case --out output
rg -m 2 '^(- 가장 가까운 비교 문헌:|- 남은 차이:)' output/검토.md
```

The actual plant-pot draft compared six documents, including `CN207541452U`, and produced this excerpt:

```text
- 가장 가까운 비교 문헌: KR102033649B1
- 남은 차이: 수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건. — 한 번의 일시적인 건조 측정값만으로는 펌프가 기동하지 않도록 한다.
```

`명세서.hwpx` and `명세서.md` contain the specification, Korean claims and abstract. `도-1.svg` / `도-1.tiff` and the second figure are a block diagram and a flowchart. `검토.md` records open questions, source comparisons and the limits of the search. Install a local Korean font such as Noto Sans CJK KR for the drawings. These outputs are not a patentability opinion or filing acceptance. Review them with a patent attorney and prepare any necessary mechanical views separately.

## Closeness study

A small evaluation on six US cases compared the top three documents from the agent's iterative search and the saved one-shot patgr ranking with pre-cutoff examiner references. The best agent document ranked nearer than the best document from either comparison set in all six. In two cases none of the documents was genuinely close to the distinguishing mechanism.

The scoring was based on claims and abstracts, not full descriptions or figures. One reader did the scoring; access to the agent's reasons weakened the blinding. The search routes did not have equal exposure to the same information. Some source texts were machine-translated or truncated. A later non-blind abstract check covered five cases, not all six. These are closeness judgments within a small pool, not a recall estimate or a test of whether the examiner citations were correct.
