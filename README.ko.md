<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/logo.svg" width="96" height="96" alt="patgr 로고: 번호가 붙은 청구항 문서">

# patgr

**아이디어 몇 줄로 특허 명세서 초안을. 비슷한 특허의 청구항과 대조해 가며 씁니다.**

[English](https://github.com/elfenomenokim/patgr/blob/main/README.md) · [설치](#설치) · [처음 써 보기](#처음-써-보기) · [명령어와 한계](https://github.com/elfenomenokim/patgr/blob/main/docs/ko/guide.md)

[![tests](https://github.com/elfenomenokim/patgr/actions/workflows/tests.yml/badge.svg)](https://github.com/elfenomenokim/patgr/actions/workflows/tests.yml) [![라이선스](https://img.shields.io/github/license/elfenomenokim/patgr)](https://github.com/elfenomenokim/patgr/blob/main/LICENSE)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-dark.gif">
    <img width="880" src="https://raw.githubusercontent.com/elfenomenokim/patgr/main/docs/demo/draft-light.gif" alt="화분 아이디어 초안에서 가장 가까운 문헌과 남은 차이점을 확인하고 청구항 1을 읽는 화면">
  </picture>
</p>

일하다 떠오른 아이디어와 비슷한 특허가 궁금하거나, 명세서를 어떻게 써야 할지 막막할 때 쓰는 무료 명령줄 도구입니다. 클로드나 코덱스 같은 에이전트가 웹에서 비슷한 특허를 찾아 단계마다 글을 쓰고, patgr는 순서를 알려 주며 청구항을 읽어 와 근거를 검사합니다.

이렇게 시키면 됩니다.

- "patgr로 idea.txt의 특허 명세서 초안 만들어 줘"
- "patgr로 US11234567B2 청구항을 읽고 독립항을 쉬운 말로 풀어 줘"
- "patgr로 US11234567B2가 인용한 특허를 보여 줘"

## 다른 점

- **큰 다운로드 없이 시작합니다.** patgr는 가입할 것이 없고(에이전트 요금제는 따로), 설치하면 바로 미국 특허 청구항을 읽습니다. 아래 화분 예제는 맥에서 Claude Sonnet으로 설치 뒤 초안까지 약 5분 걸렸습니다.
- **근거 문장을 원문과 맞춰 봅니다.** 에이전트가 옮긴 문장이 그 청구항에 없으면 받지 않습니다.
- **고르는 사람은 발명자입니다.** 에이전트가 낸 개선안은 제안으로 표시하고, 고르거나 거절해야 다음으로 넘어갑니다.
- **검토받기 좋은 파일이 나옵니다.** 명세서(HWPX, Markdown), 블록도와 흐름도, 그리고 검색어·읽은 문헌·남은 차이를 적은 검토 보고서입니다. 예제의 HWPX는 특허청 명세서작성기에서 제출 형식으로 변환해 봤습니다(출원은 안 함).

## 설치

[Rust](https://rustup.rs/)와 C 컴파일러가 필요합니다. 컴파일러는 맥에서 `xcode-select --install`, 리눅스는 build-essential, 윈도우는 MSVC Build Tools입니다. 처음 설치는 컴파일에 몇 분 걸립니다.

```sh
cargo install --git https://github.com/elfenomenokim/patgr --locked
patgr --version
```

`patgr 0.13.2` 같은 버전이 나오면 됩니다. 도면을 만들려면 한국어 글꼴(맥에는 기본 포함, 그 밖에는 Noto Sans CJK KR)이 필요합니다.

## 처음 써 보기

**1. 설치합니다.** 위 명령으로 설치합니다. 클로드 코드나 코덱스도 있어야 합니다.

**2. 잘 되는지 확인합니다.** 계정 없이 미국 특허 한 건의 청구항 19개가 JSON으로 나옵니다.

```sh
patgr claims US11234567B2
```

**3. 빈 폴더에 `idea.txt`를 만듭니다.** 지어낸 화분 아이디어입니다. UTF-8로 저장하세요.

```text
화분 본체, 저수조, 수분 센서, 펌프 및 급수 제어기를 포함하는 자동 급수 화분.
토양 수분의 반복 측정값으로 건조를 감지할 때 저수조의 물을 토양으로 보내는 급수 제어.
수분 센서의 두 건조 측정값이 연속일 때에만 펌프를 기동시키는 조건.
```

**4. 그 폴더에서 `claude`나 `codex`를 켜고 시킵니다.** 명령 실행과 웹 검색을 물으면 내용을 보고 허용합니다. 진짜 발명이라면 먼저 아래 [알아 둘 것](#알아-둘-것)을 읽으세요.

```text
idea.txt로 특허 명세서 초안을 만들어 줘. patgr draft new로 시작해서 patgr draft next가 알려 주는 단계를 review_ready까지 따라가. 기준일은 2020-01-01이고, 예시로 지어낸 발명이야.
```

기준일보다 먼저 공개된 문헌만 비교합니다. 진짜 발명이면 오늘 날짜나 우선일로 바꾸세요.

**5. 개선안을 골라 달라고 멈추면** 이 예제에서는 "개선안은 없음으로 해"라고 답합니다. `output` 폴더에 `명세서.hwpx`, `검토.md`, 도면이 생깁니다. 문헌과 문장은 실행할 때마다 다를 수 있습니다.

## 알아 둘 것

- **초안입니다.** 특허를 받을 수 있는지는 판단하지 않습니다. 출원 전에 변리사 검토를 받으세요.
- **선행기술을 놓칩니다.** 인덱스를 받아 쓰는 내장 검색 `check`는 시험에서 심사관이 인용한 미국 문헌 38건 중 2건을 찾았습니다. 안 나왔다고 없는 것이 아닙니다.
- **진짜 발명이라면 조심하세요.** 원문은 클로드·코덱스 서비스에 전달됩니다. 시험에서 에이전트는 핵심 특징까지 웹 검색어에 넣었습니다.
- **더 넓은 검색에는 준비가 필요합니다.** `check`의 미국 검색은 약 32GB 인덱스를, 한국 특허는 [KIPRIS 키](https://github.com/elfenomenokim/patgr/blob/main/docs/ko/guide.md#한국-특허)를 요구합니다.
- **맥에서 써 봤습니다.** 리눅스와 윈도우는 자동 빌드와 시험만 합니다.

[명령어, 검색 설정, 전체 한계](https://github.com/elfenomenokim/patgr/blob/main/docs/ko/guide.md) · [화분 예제 자세히(영어)](https://github.com/elfenomenokim/patgr/blob/main/docs/draft-quick-start.md) · [바뀐 점](https://github.com/elfenomenokim/patgr/blob/main/CHANGELOG.md) · [기여](https://github.com/elfenomenokim/patgr/blob/main/CONTRIBUTING.md)

---

명세서 첫 장 앞에서 막힌 적이 있다면 별 하나 눌러 주세요. 같은 처지의 사람이 찾기 쉬워집니다. 잘못된 점은 [이슈](https://github.com/elfenomenokim/patgr/issues)로 알려 주세요.

[MIT](https://github.com/elfenomenokim/patgr/blob/main/LICENSE) · [데이터 출처](https://github.com/elfenomenokim/patgr/blob/main/NOTICE) · 특허청, KIPRIS, Google과 관계없는 개인 프로젝트입니다.
