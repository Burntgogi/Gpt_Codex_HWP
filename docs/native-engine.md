# HWP·HWPX 긴 문서 읽기와 다단 HWPX 생성

## Rust로 기존 도구 9개 실행하기

Windows용 Rust 전용 ZIP을 풀고 신뢰하는 문서 폴더를 하나 지정한다. 실행 시 Node.js, npm, TypeScript, Python을 설치할 필요가 없다. 기존 플러그인과 같은 도구 이름이므로 동시에 등록할 때는 서버 선택에 주의한다.

    {
      "mcpServers": {
        "codex-hwp-rust": {
          "command": "D:/codex-hwp/bin/codex-hwp-native.exe",
          "args": ["mcp", "--root", "D:/docs"]
        }
      }
    }

- 이 모드에서 에이전트는 지정한 폴더 안의 파일을 읽고 새 파일을 쓸 수 있다. 비어 있거나 복사본만 둔 전용 폴더를 권장한다. 상위 폴더 이동, 링크·정션, 기존 출력 덮어쓰기를 거부한다. 다른 프로세스가 폴더를 바꿀 수 있는 공동 작업 위치에서는 사용하지 않는다. 출력 폴더는 먼저 만들어 둔다. 원본을 하나씩만 열어 주려면 아래 고정 경로 모드를 쓴다.
- 서버는 hwp_read, hwp_detect_format, hwp_validate, hwp_generate_hwpx, hwp_render_preview, hwp_create_svg_asset, hwp_patch_document, hwp_fill_form, hwp_insert_image를 제공한다. tools/list에 실제 인수 스키마가 있다.
- 큰 파일에서는 hwp_read의 text_only와 query 또는 queries를 함께 사용한다. reuse는 내용 해시와 읽기 모드가 같은 요청에 한해 30초 동안 검색을 재사용한다. 전체 Markdown 변환은 64 MiB, 응답은 8 MiB까지다. HWPX pages는 명시적인 쪽 나눔 기준이다.
- include_styles를 켜면 HWPX 본문과 제목 서식, HWP 5의 글꼴·글자 모양·문단 모양·그림 참조를 확인한다. HWP 5 본문은 읽기 순서로 제공한다. extract_images와 기존 하위 폴더 output_dir를 지정하면 참조된 지원 그림을 원본 형식으로 추출한다. HWP 5는 읽기 전용이다.
- 원본 양식을 그대로 유지하려면 hwp_fill_form에 fields를 전달한다. 이름이 같은 누름틀이나 셀이 있으면 이를 우선하고, 없으면 라벨과 빈칸을 찾는다. 동명이 여러 곳이면 require_unique를 켜거나 배열로 값을 보낸다. 결과의 unmatched와 rejected를 확인한다. hwp_patch_document는 재검증되는 문단·셀 글자 수정에 사용한다. 둘 다 원본을 보존하고 새 경로에 쓴다.
- hwp_validate의 layout_check는 SVG 생성에 사용하는 예상 배치와 경고도 반환한다. hwp_render_preview는 PNG 등 내장 그림, 글자 크기, 다단, 병합 셀을 반영한다. 복잡한 수식, 부동 그림, 줄 폭과 페이지 수는 한글과 차이가 생길 수 있다. preview는 본문 4 MiB, 구역 XML당 16 MiB까지 상세 서식 분석을 시도한다. 검사 결과의 경고를 확인한다.
- 일회성 호출은 같은 실행 파일의 oneshot --root D:/docs 인수로 실행한다. UTF-8 JSON을 표준 입력으로 전달하거나 --request request.json --response response.json을 추가한다. 성공 결과는 structuredContent에 담긴다.

    {"schemaVersion":1,"tool":"hwp_generate_hwpx","arguments":{"markdown":"# 실험 기록\n측정값을 정리합니다.","output_path":"결과.hwpx","layout":{"font_pt":11}}}

## Rust 전용 MCP 서버

단일 입력 문서를 반복해서 읽거나 새 HWPX 한 개를 생성할 때 사용한다. Rust 전용 ZIP은 압축을 풀면 바로 실행할 수 있다. Node.js, npm, Python, Rust 설치가 필요 없다. 아래는 Windows MCP 설정 예시다. 실행 파일과 문서의 절대 경로를 실제 로컬 경로로 바꾼다.

```json
{
  "mcpServers": {
    "hwp": {
      "command": "D:/codex-hwp/bin/codex-hwp-native.exe",
      "args": ["mcp", "--input", "D:/docs/원본.hwpx", "--output", "D:/docs/새문서.hwpx"]
    }
  }
}
```

- 읽기 전용이면 `--output`과 그 값을, 생성 전용이면 `--input`과 그 값을 생략한다. 지정한 도구만 등록한다. 신뢰할 수 있는 로컬 폴더에서 사용한다. 문서 내용은 연결한 클라이언트에 제공된다.
- `hwp_read_native`에 `{"structure":true,"ranges":[{"offset":0,"limit":2000}],"queries":["대출"]}`를 전달한다. 텍스트 결과의 JSON에 `ranges`, `results`, `structure`가 담긴다. 위치는 UTF-16 기준이다. 첫 읽기에서 열린 파일의 내용을 인덱싱한다. 원본 수정 후 새 내용을 읽으려면 서버를 재시작한다. 입력은 최대 512 MiB, 메모리에 유지하는 인덱스 본문은 최대 64 MiB다. Rust 전용 MCP에서는 초과 블록을 운영체제 임시 폴더의 익명 파일에 최대 512 MiB까지 보관한다. 서버 종료 시 닫힌다. 임시 데이터는 별도 암호화하지 않으므로 신뢰하는 로컬 임시 폴더를 사용한다.
- `hwp_generate_hwpx_native`에는 아래 `compose-json`과 같은 객체를 보낸다. 예를 들어 `{"markdown":"# 연습지\n|항목|값|\n|---|---|\n|가|12|"}`를 보낸다. 호출에 파일 경로를 넣지 않는다. 지정한 파일이 존재하면 덮어쓰지 않는다. 성공 시 반환되는 `counts`는 입력 블록 기준의 표·그림·수식 수다. `equations` 기본값은 `literal`이다. 성공 후 다시 생성하려면 새 출력 경로로 서버를 시작한다.
- MCP 2025-06-18 stdio의 초기화, ping, 도구 목록과 도구 호출을 순차 처리한다. 한 줄은 줄바꿈 포함 25 MiB, 읽기 인수는 192 KiB, 생성 인수는 24 MiB까지다. 한 줄이 상한을 넘으면 그 줄을 버리고 ID가 null인 REQUEST_LIMIT 오류를 보낸다. 요청별 ID가 필요한 클라이언트는 전송 전에 크기를 확인한다. 이 모드는 시작할 때 지정한 경로만 사용한다. 여러 문서와 SVG를 처리할 때는 --root 모드를 사용한다.

개발자는 빌드 후 패키지 폴더에서 `python -B benchmarks/stdio-snapshot.py`로 300 MiB 본문의 새 연결과 단일 연결을 대조할 수 있다. Python, Pillow와 psutil이 필요하다. 같은 실행 파일로 첫 요청에 검색을 포함한 구간 여덟 개를 읽고 결과가 동일할 때만 측정값을 출력한다. `--style`을 붙이면 같은 300 MiB 문서의 서식을 추출하고 전체 본문 글자 수까지 대조한다. 반복 본문은 압축이 잘 되므로 비정형 문서나 이미지 위주의 파일에 그대로 적용할 수 없다. `--entropy`를 추가하면 난수 기반 300 MiB 문서로 인덱스 한도를 넘긴 뒤 끝부분의 범위와 검색 결과를 확인한다.

## 내 양식에서 본문 서식 가져오기

한글에서 평소 쓰는 서식을 HWPX로 저장한다. 빈 문서를 저장하면 그 환경의 바탕글을 읽을 수 있다. Rust 전용 MCP 실행 인수 예시는 다음과 같다.

    ["mcp", "--template", "D:/docs/참고양식.hwpx", "--output", "D:/docs/문제지.hwpx"]

서버를 시작할 때 양식을 한 번 읽는다. 에이전트가 별도로 내용을 읽을 필요는 없다. `hwp_style_native`에 `{}`를 전달하면 감지한 `layout`, 기준(`source`), 선택한 서식의 공백 제외 글자 수와 참조 ID를 확인할 수 있다. `hwp_generate_hwpx_native` 호출 예시는 다음과 같다.

    {"markdown":"# 자료 해석\n다음 표에서 증가량을 구하시오.\n|월|권수|\n|---|---|\n|3월|1560|","layout":{"preset":"exam","typography":"auto","line_spacing":170}}

- 직접 명시한 값이 우선한다. 비어 있는 항목은 양식의 본문에서 가져온다. 그래도 비어 있으면 `typography`가 `auto`일 때 시험지는 11.5pt·자간 0%·행간 150%, 신문은 10pt·자간 −2%·행간 140%를 쓴다. 그 밖에는 10pt·자간 0%·행간 160%다. 이 수치는 제작 기본값이며 설치된 한글의 설정은 바꾸지 않는다.
- `font_name`은 한글 본문, `latin_font_name`은 영문 본문 글꼴이다. 각각 1~64자다. `font_pt`는 7~32pt, `letter_spacing`은 −20~30% 정수, `line_spacing`은 110~200% 정수다. 한글 자간을 한글·영문에 공통 적용한다. 참고 양식의 개요 수준 1·2를 감지하면 제목·소제목의 한글 글꼴, 크기, 색상, 자간, 정렬 및 행간을 가져온다. 양식이 없을 때는 본문 크기의 1.8배와 1.4배, 행간은 각각 20%p와 10%p를 더한다. 해당 글꼴이 설치되어 있어야 같은 모양이 나온다.
- 구역 바로 아래의 문단과 글자 모양 조합 중 글자가 가장 많은 조합을 고른다. 개요 제목(OUTLINE)과 표·머리말·각주 안쪽은 제외한다. 일반 문단으로 작성한 긴 제목이 본문보다 많은 문서에서는 감지 결과를 확인하고 직접 덮어쓸 수 있다. 동점이면 바탕글, 이후 낮은 참조 번호를 우선한다. 본문이 없으면 바탕글 정의를 읽는다. 지원 범위 밖의 값과 고정 높이 행간은 생략한다. 용지·여백·단 수는 기본적으로 별도 지정한다.
- 양식은 HWPX만 지원하며 머리 XML은 8 MiB, 글꼴과 서식 정의 합계 및 사용 조합은 각각 8,192개까지다. 서식값만 전달하며 본문·첨부·XML을 복제하지 않는다. 보호 문서나 손상된 패키지는 실패한다.
- 명령행에서 `style-json`에 HWPX 파일을 표준 입력으로 직접 연결하면 같은 결과를 얻는다. 탐색 가능한 파일 핸들이 필요하다. 생성 시 `compose-json --template 절대경로`로 지정한다. --root 모드에서는 생성 요청의 최상위 `template_path`에 허용 폴더의 HWPX 경로를 지정한다. 두 방식 모두 `layout` 필드를 공유한다.

### 용지와 문단, 표 여백

`layout.inherit_page`를 true로 설정하면 첫 구역의 용지 크기와 방향, 네 쪽 여백, 동일 폭 단의 개수와 간격을 가져온다. 양식이 필요하며 직접 지정한 치수와 단 수가 우선한다. 개별 치수는 용지 프리셋보다 우선한다. 머리말·꼬리말 영역과 제본 여백은 상속하지 않는다. 여백은 `margin_mm` 한 값 또는 `margins_mm` 배열에 왼쪽·오른쪽·위·아래 순으로 지정한다.

    {"markdown":"새 문서 본문","layout":{"inherit_page":true,"align":"LEFT","indent_pt":10,"before_pt":0,"after_pt":4,"char_width":95,"cell_padding_pt":[4,3]}}

- `align`은 JUSTIFY, LEFT, RIGHT, CENTER 중 하나다. `indent_pt`는 −72~72pt이며 음수는 내어쓰기다. `before_pt`와 `after_pt`는 문단 앞뒤 간격으로 각각 0~72pt다. 한글 장평 `char_width`는 50~200%이며 본문과 표의 한글·영문에 적용한다. 기본값에 해당하는 확장 필드는 분석 결과에서 생략할 수 있다.
- `cell_padding_pt`는 표의 좌우·상하 안쪽 여백이며 각각 0~20pt다. 대칭 여백을 가진 첫 표에서 가져온다. 문단 들여쓰기와 문단 간격은 표와 그림의 위치에 적용하지 않는다. 표 전체의 경계선이나 병합 모양을 새 문서에 복제하는 기능은 지원하지 않는다.

## Rust 단독 문서 검사와 사본 편집

실행 인수에 `--edit`와 원본의 절대 경로를 지정하면 원본을 한 번 임시 파일에 고정한다. 도구에 파일 경로를 입력하지 않는다. 출력 경로를 생략하면 검사만 사용할 수 있다.

    ["mcp","--edit","D:/docs/양식.hwpx","--output","D:/docs/작성본.hwpx"]

- `hwp_detect_format_native`와 `hwp_validate_native`는 빈 객체를 받는다. HWP 5·HWPX의 본문을 읽고 HWPX에서는 모든 ZIP 항목의 CRC를 확인한다. 결과를 재사용한다. 전체 표준 준수나 실제 지면을 판정하는 검사는 아니다.
- `hwp_patch_document_native`에는 `{"changes":[{"find":"기존 제목","replace":"새 제목","expected":1}]}`을 전달한다. 모든 검색은 원문 기준이다. `hwp_fill_form_native`는 같은 구조에서 find를 `학급`으로 주면 `{{학급}}` 표시를 바꾼다. 한 번에 64개 규칙까지 지원한다. 일반 텍스트 요소 안의 겹치지 않는 일치만 처리한다. 텍스트 요소 사이의 분할, CDATA, 한글 전용 필드 컨트롤은 지원하지 않는다. 줄바꿈 없이 입력한다.
- `hwp_replace_image_native`는 `{"id":"image1","png_base64":"..."}`처럼 전달한다. BinData/image1.png의 원본 픽셀 크기를 유지한다. BMP·JPEG도 각 입력 필드를 통해 PNG로 변환한다. 같은 자산을 여러 곳에서 참조하면 모두 교체된다.
- 위 편집은 HWPX만 지원한다. 원본의 스타일과 변경하지 않은 항목을 유지하고 기존 텍스트 미리보기를 다시 쓴다. 서명·암호화, 별도의 미리보기 이미지나 스크립트 폴더, .ole 항목이 있는 문서는 거부한다. 일반 한글에서 다시 저장한 파일에도 이런 항목이 포함될 수 있다. 텍스트 편집은 구역당 32 MiB, 삽입 문자열의 XML 합계는 16 MiB까지다. 임시 파일을 다시 읽고 기존 경로를 덮어쓰지 않는 방식으로 한 번만 저장한다. 기밀 정보 삭제 용도로 사용하지 않는다.

## 구역, 양식 및 개체 작성

다음 요청을 UTF-8 JSON으로 저장하고 `bin/codex-hwp-native.exe oneshot --root D:/docs --request request.json --response result.json`을 실행한다. 요청과 출력은 지정 폴더 안에 둔다. macOS와 Linux에서는 확장자를 뺀 실행 파일을 사용한다.

```json
{
  "schemaVersion": 1,
  "tool": "hwp_generate_hwpx",
  "arguments": {
    "output_path": "도서관.hwpx",
    "markdown": "# 도서관 통계\n{{field:기관명|기관명을 입력하세요}}\n{{section}}\n## 월별 기록\n{{list:1}} 대출 현황\n{{keep}} 다음 표에서 합계를 구하세요.\n{{table:loans}}\n자료 출처{{footnote:예시 자료}}",
    "sections": [{"hide_first":true},{"width_mm":297,"height_mm":210,"columns":2,"header":"도서관 소식","page_number":true,"start_page":1}],
    "tables": {"loans":{"header_rows":2,"widths":[2,1,1],"caption":"월별 대출 권수","rows":[[{"text":"항목","row_span":2},{"text":"대출","col_span":2}],["1월","2월"],["도서","1200","1350"]]}}
  }
}
```

- 지시문은 줄 단위다. {{section}}으로 구역을 나누며 sections를 주면 구역당 한 항목을 지정한다. 구역별 용지, columns, margins_mm, gap_mm, header, footer, page_number, start_page, hide_first를 사용한다. {{page}}와 {{column}}은 쪽·단 나눔이다.
- {{list:1}}부터 {{list:7}}까지 한글의 문단 번호를 사용한다. {{keep}}은 다음 문단과 함께 두려는 문단 앞에 붙인다. 제목에는 문단 보호를 자동으로 켠다. 각주와 미주는 문장 끝에 {{footnote:내용}} 또는 {{endnote:내용}}으로 쓴다.
- 표에서 병합으로 덮이는 칸은 생략한다. widths는 열별 상대 폭이다. 일반 Markdown 표는 쪽별로 분할될 수 있다. 병합 표는 한글에서 셀 단위로 나눈다.
- 그림은 images에 {"id":"chart","image_path":"chart.png","width_mm":80,"align":"CENTER","caption":"대출량","wrap":"inline"}을 추가하고 {{image:chart}}를 삽입한다. 같은 ID의 그림을 재사용한다. 기본 PNG 저장, inline 외 square, front, behind 배치를 지원한다. 부동 개체는 한글 인쇄 화면에서 확인한다.
- 고정 경로 모드와 compose-json은 기본 Markdown을 제공한다. 이 절의 고급 지시문은 --root의 hwp_generate_hwpx에 사용한다.

## 초안과 인쇄 전에 확인할 사항

hwp_render_preview는 문서에 지정된 한글·영문 글꼴을 설치된 글꼴에서 찾아 글자 폭, 장평, 자간, 퍼센트 행간과 정렬을 반영한다. stats.measured_glyphs는 실제로 글자 폭을 읽은 수다. unmeasured_glyphs는 요청한 글꼴의 정보를 읽지 못해 추정한 수다. 문서가 제공한 글꼴 파일은 열지 않는다. 글꼴 지정이 없는 글자와 지원하지 않는 복잡한 수식도 추정한다.

- **Windows(한글 미설치 환경 포함)**: 한글 프로그램 글꼴(`함초롬바탕`, `HY신명조` 등)이 없으면 Windows 기본 한글 글꼴(`Malgun Gothic`, `Batang`, `Dotum`, `Gulim`)로 자동 별칭 매핑한다.
- **Linux / macOS**: `Noto Sans CJK KR`, `Noto Serif CJK KR`, `NanumGothic`, `NanumMyeongjo`, `UnDotum`, `Apple SD Gothic Neo` 등을 자동 탐색한다. Linux 배포판에서는 `fonts-noto-cjk` 또는 `fonts-nanum` 패키지 설치를 권장한다.
- **한글 글꼴이 전혀 없는 최소 Linux 컨테이너**: 설치된 글꼴이 없더라도 중단되지 않고 결정적 1em 비례 폭 추정으로 조판을 완료하며 `stats.unmeasured_glyphs`와 경고에 기록한다. `glyph_paths: true` 모드에서도 해당 글리프가 없는 경우 `.notdef` 깨짐 경로를 굽지 않고 `<text>` 폴백으로 원문을 보존한다.
- **`glyph_paths: true` 라이선스 주의**: 기본 모드(`glyph_paths: false`)는 `<text>`만 출력해 글꼴 윤곽을 포함하지 않는다. `glyph_paths: true`는 설치된 글꼴의 글리프 윤곽을 SVG `<path>`로 변환하므로, 생성된 SVG를 외부에 공개·재배포할 때는 상용 글꼴 대신 `Noto Sans CJK KR`·`NanumGothic` 등 OFL 글꼴 환경에서 생성하는 것을 권장한다.

사각형 배치 그림은 문단 기준에서 넓은 쪽에 본문을 배치한다. 그림 좌우에 동시에 흐르는 글, 한글 전용 수식, 큰 병합 표의 쪽 나눔과 인쇄 위치는 한글에서 최종 확인한다. hwp_validate에 layout_check를 켜면 파일을 추가로 쓰지 않고 미리보기 통계를 돌려준다. BROKEN_IMAGE_REFERENCE는 그림 연결, BROKEN_STYLE_REFERENCE는 서식 연결, UNPAIRED_FIELD는 필드 시작과 끝을 먼저 확인한다.

독립 Rust 미리보기(`hwp_render_preview`)는 크로스플랫폼 오프라인 환경에서 구조·시각 동등성(쪽 분할, 표·그림 배치, 허용오차 잉크 일치)을 목표로 하며 한글 엔진과의 RGB 픽셀 완전 일치를 보증하지 않는다. Windows에서 설치된 한글과 동일한 인쇄 픽셀 결과가 필요하면 `scripts/hancom-preview.ps1`을 사용한다. 이 스크립트는 문서 열기 직후 `SetPos(0,0,0)`과 `MovePos(2,0,0)`으로 커서를 본문 처음으로 옮겨 표 셀 안에 커서가 저장된 문서에서도 전체 쪽을 출력한다.

같은 대용량 파일의 여러 구간이 필요하면 --input 세션을 유지한다. 64KiB 단위로 분할하고 반복 주기 전체가 같은 블록은 반복 구간만 보관한다. 압축 효과가 낮은 본문은 원문으로 보관하며 독립 세션에서 8MiB 이후 임시 파일을 우선 사용한다. 저장 데이터 상한은 메모리 64MiB와 임시 파일 512MiB다. 프로세스 전체 사용량은 파서와 출력 버퍼만큼 더 크다. 세션을 닫으면 임시 데이터도 닫힌다.

## 개발 및 통합 검증

packages/gpt-codex-hwp에서 Rust 1.93 이상으로 `cargo build --release --locked --manifest-path rust/Cargo.toml`을 실행한다. 배포는 `python -B scripts/package-native.py`를 사용한다. 잠긴 의존성의 라이선스와 체크섬을 포함한 호스트용 ZIP이 생성된다. 검증은 rustfmt, Clippy와 Python psutil, Pillow, z3-solver를 설치하고 `python -B benchmarks/verify-all.py`를 실행한다. Windows에서 한글과 pywin32가 있으면 --hancom을 붙인다. 보고서와 통합검증.hwpx는 benchmark-output의 실행별 디렉터리에 저장된다.

--policy는 Node.js로 저장소 정책 테스트도 실행한다. --cross-check TARGET은 설치된 Rust 대상의 컴파일 검사를 추가한다. Windows에서 --compare-38을 추가하면 로컬에 보관한 38차 배포 ZIP의 SHA-256을 확인한 뒤 동일한 300MiB 입력에서 두 실행 파일의 응답과 소요 시간을 비교한다. --hancom은 한글에서 두 쪽을 열고 제목, 인쇄 이미지의 크기와 색상, HWP 5 재추출을 검사한다. 한글의 파일 접근 확인이 필요할 수 있다. 과거 사례의 partial은 일부 조건만 검사했다는 뜻이며 superseded는 해당 구성 요소가 폐기됐다는 뜻이다.

## 문서 일부 읽기와 큰 그림 묶음

먼저 hwp_read에 {"file_path":"자료.hwpx","text_only":true,"structure":true}를 보내면 본문을 생략하고 표·그림·수식의 UTF-16 위치와 개수를 받는다. 같은 호출에 "ranges":[{"offset":0,"limit":2000}]를 추가해 필요한 구간만 읽는다. 최대 256구간, limit 합계 64000까지 지원한다. 검색어를 함께 보낼 수 있고 search_from으로 검색 시작점을 지정한다. reuse를 켜면 같은 세션에서 파일 지문을 대조하고 인덱스를 재사용한다.

hwp_generate_hwpx의 large_images를 true로 지정하면 그림을 하나씩 PNG로 변환해 출력 ZIP에 바로 쓴다. 그림 한 장은 25MiB, 정규화된 그림 합계는 384MiB, 전체 화소 수는 1억까지 허용한다. 기본 합계는 64MiB다. hwp_read에서 HWPX의 그림을 모두 추출할 때도 large_images를 켜면 기본 128MiB에서 384MiB로 늘어난다. 미리보기는 별도 예산을 초과한 그림에 자리표시자를 쓴다.

검증할 때 --large-write는 300MiB 이상의 그림 문서를 생성하고 다시 추출해 원본 픽셀과 비교한다. --compare-39는 39차 Windows 배포본과 동일한 검색 요청 결과를 대조한다. 실제 인쇄 검사가 필요하면 --hancom을 지정한다. 이전 실기 검사와 같은 문서인 경우에는 새 실행 여부를 구분해 기록한다.

## 같은 세션에서 원문 버전을 고정해 읽기

첫 hwp_read 요청에 text_only, reuse, structure를 true로 지정한다. 받은 source_fingerprint를 다음 요청의 snapshot_fingerprint로 보내고 같은 경로와 text_only, reuse를 유지한다. 이때 ranges 또는 queries로 필요한 부분만 받는다. snapshot이 true이면 원본 파일이 교체되었더라도 이전 본문의 결과다. 파일 경로는 계속 읽을 수 있어야 하며 include_styles와 함께 쓸 수 없다. 같은 서버에서 마지막 사용 후 30초를 넘기거나 다른 문서가 캐시를 대체하면 SNAPSHOT_EXPIRED를 반환한다. 최신 내용을 확인하려면 snapshot_fingerprint를 생략한다. 파일 편집 전에는 최신 내용을 확인한다.

검증기에 --compare-44를 주면 로컬 44차 배포본과 번갈아 측정한다. --corpus 폴더는 지정한 폴더 바로 아래의 HWP와 HWPX를 임시 복사해 검사한다. 문서명.hwpx.png가 있으면 첫 쪽의 비교 기준으로 사용한다. --hancom은 설치된 한글에서 두 쪽을 다시 렌더링한다. 두 이미지 비교에는 Python resvg-py와 Pillow가 필요하다. 비교 통계는 글자·그림 영역의 교집합을 합집합으로 나눈 값이며 문서의 의미나 인쇄 품질을 보증하지 않는다.

## 한글 인쇄 화면이 필요한 경우

Windows용 ZIP에는 선택 도구 bin/hancom-preview.ps1이 있다. 설치된 한글과 Windows PowerShell 5.1이 필요하다. 신뢰하는 로컬 파일에만 사용한다. 한글의 파일 접근 확인 창이 뜰 수 있다. 출력 위치에는 새 파일명을 사용한다.

    powershell.exe -NoProfile -File .\bin\hancom-preview.ps1 -InputPath .\보고서.hwpx -OutputPath .\인쇄.svg -FirstPage 1 -PageCount 2

기본값은 첫 쪽 하나다. 한 번에 최대 32쪽까지 지정한다. 각 쪽을 한글에서 96dpi로 렌더링하고 PNG로 변환한 뒤 SVG 한 파일에 넣는다. 페이지 사이에는 20픽셀 여백을 둔다. 출력 한도는 128MiB다. 이 미리보기는 글자를 검색하거나 강조할 수 없다. 검색과 빠른 검토에는 Rust의 hwp_render_preview를 사용한다. 한글을 호출하는 선택 도구는 MCP가 자동 실행하지 않는다.

한글 자동화 실행 환경과 인쇄 설정에 따라 같은 파일의 줄 나눔과 배치가 달라질 수 있다. 쪽 수나 해상도만으로 다른 컴퓨터의 출력까지 일치한다고 판단하지 않는다. 한글 인쇄 미리보기에서 최종 확인한다. 한글이 파일 접근을 요청하면 해당 파일의 경로를 확인한다.

## 독립 미리보기와 보관된 한글 출력 비교

Rust 미리보기는 HWPX의 글자 크기와 줄 간격을 조합한 뒤 픽셀로 반올림한다. 양쪽에 적용되는 단순한 머리말과 꼬리말에는 구역의 첫 쪽 숨김 설정을 적용한다. 아래 가운데 숫자 쪽 번호, 그림·표 아래 캡션, 본문에 붙는 짧은 각주도 구분한다. 긴 각주와 복잡한 개체는 본문에 남을 수 있다. 한글의 글꼴 대체, 줄 나눔, 각주 공간과 셀 높이 계산을 완전히 재현하지는 않는다.

패키지 폴더에서 `python -B benchmarks/verify-all.py --focus-print-history <한글출력폴더> <이전독립SVG>`로 비교한다. 한글출력폴더에는 같은 통합검증.hwpx, 한글인쇄.svg와 두 쪽의 RGB 해시를 기록한 verification.json이 있어야 한다. 이전독립SVG에는 그 문서로 생성한 이전 버전의 검색 가능한 SVG를 지정한다. 비교용 한글 그림은 Rust 실행 파일에 전달하지 않는다. 보고서의 independentPreview.success는 비교 실행 성공 여부이고 result.exact가 모든 픽셀의 일치 여부다.

같은 검증에서 여섯 결함의 현행 동작과 과거 구현을 따로 실행한다. history-ledger.py의 --replay는 Git에 보관된 고정 커밋을 임시 폴더에 풀고 로컬 Node.js, tsx, JSZip과 당시 개발 의존성을 사용한다. 내려받거나 플러그인에 포함하지 않는다. archivedReplay.counts에는 과거 구현에서 실제로 실행한 입력 수가 기록된다. covered는 지정한 회귀 조건의 통과를 뜻한다. 입력 전체에 대한 수학적 증명이나 운영체제 핸들 추적을 뜻하지 않는다.
