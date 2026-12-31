# Codex HWP

한글에서 편집할 수 있는 HWPX를 만드는 로컬 문서 도구입니다. HWP 5와 HWPX를 읽고, 원본 서식에 값을 채우거나 표·그림·수식이 들어간 문서를 새로 만듭니다.

## 빠른 시작

현재 소스는 Rust 전환판입니다. 소스 체크아웃에서 배포 ZIP을 만들려면 Rust 1.93 이상과 Python 3.11 이상으로 다음 명령을 실행합니다.

```sh
python -B packages/gpt-codex-hwp/scripts/package-native.py
```

출력된 호스트용 ZIP을 전용 폴더에 풉니다. 실행에는 패키지의 실행 파일만 필요합니다. Windows에서 다음 예시의 경로를 바꿔 MCP 클라이언트에 등록합니다. macOS와 Linux에서는 해당 플랫폼에서 빌드한 실행 파일을 사용합니다.

```json
{
  "mcpServers": {
    "codex-hwp": {
      "command": "D:/codex-hwp/bin/codex-hwp-native.exe",
      "args": ["mcp", "--root", "D:/docs"]
    }
  }
}
```

전용 작업 폴더를 먼저 만드세요. 에이전트는 그 아래의 문서를 읽고 파일을 추가할 수 있습니다. 기존 파일을 덮어쓰지 않습니다. 다른 프로세스가 파일이나 디렉터리를 바꾸는 공유 위치는 피하세요.

## 문서 작성

- 양식 채우기는 `hwp_fill_form`으로 누름틀, 이름을 지정한 셀 또는 라벨을 찾습니다.
- 새 보고서에는 `hwp_generate_hwpx`와 `template_path`를 사용합니다. 원본의 모든 장식과 개체를 복제해야 하는 경우 사본 편집을 사용하세요.
- `hwp_read`의 `include_styles`로 서식을 확인하고, `extract_images`와 `output_dir`로 그림을 추출합니다.
- `hwp_validate`와 `hwp_render_preview`로 결과를 검사합니다. 인쇄 전 한글에서 쪽 나눔과 부동 개체 위치를 확인하세요.

[문법과 제한](../../docs/native-engine.md) · [개발 및 검증](../../docs/DEVELOPMENT.md) · [보안 정책](../../SECURITY.md) · [라이선스](LICENSE)

본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.
