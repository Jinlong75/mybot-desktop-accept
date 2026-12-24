// 给走查布置环境，只在一次性的云端 Windows 上用，会改显示设置。
// stage scale 150          主显示器换成 1920×1080、放大到 150%
// stage plain <命令行>     不带管理员权限运行，和普通人平时打开程序一样；输入输出原样接过去
// 编译：gcc -municode -o stage.exe stage.c -ladvapi32 -luser32
#define _WIN32_WINNT 0x0A00
#include <stdio.h>
#include <windows.h>
#include <aclapi.h>

static int fail(const char *step) {
  fprintf(stderr, "stage: %s 没成，错误 %lu\n", step, GetLastError());
  return 90;
}

// 系统设置里的“缩放”没有公开的接口，设置程序自己用的是这两个编号。
typedef struct { DISPLAYCONFIG_DEVICE_INFO_HEADER header; INT32 min, now, max; } GetScale;
typedef struct { DISPLAYCONFIG_DEVICE_INFO_HEADER header; INT32 to; } SetScale;
static const int STEPS[] = {100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500};

static int scale(int percent) {
  DEVMODEW mode = {.dmSize = sizeof mode, .dmPelsWidth = 1920, .dmPelsHeight = 1080,
                   .dmFields = DM_PELSWIDTH | DM_PELSHEIGHT};
  LONG changed = ChangeDisplaySettingsW(&mode, 0);
  if (changed != DISP_CHANGE_SUCCESSFUL) fprintf(stderr, "stage: 分辨率没换成（%ld）\n", changed);
  UINT32 paths = 0, modes = 0;
  if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &paths, &modes)) return fail("查显示器");
  DISPLAYCONFIG_PATH_INFO *path = calloc(paths + 1, sizeof *path);
  DISPLAYCONFIG_MODE_INFO *info = calloc(modes + 1, sizeof *info);
  if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &paths, path, &modes, info, NULL) || !paths) return fail("查显示器");
  GetScale get = {{-3, sizeof get, path[0].sourceInfo.adapterId, path[0].sourceInfo.id}};
  LONG error = DisplayConfigGetDeviceInfo(&get.header);
  if (error) return SetLastError(error), fail("查缩放");
  int want = -1;
  for (int i = 0; i < 12; i++) if (STEPS[i] == percent) want = i;
  printf("能选 %d%%～%d%%\n", STEPS[0], STEPS[get.max - get.min]);
  if (want < 0 || want + get.min > get.max) return SetLastError(ERROR_NOT_SUPPORTED), fail("这个缩放");
  SetScale set = {{-4, sizeof set, path[0].sourceInfo.adapterId, path[0].sourceInfo.id}, want + get.min};
  error = DisplayConfigSetDeviceInfo(&set.header);
  if (error) return SetLastError(error), fail("改缩放");
  Sleep(2000);
  SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
  HWND probe = CreateWindowW(L"STATIC", L"", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
  int now = GetDpiForWindow(probe) * 100 / 96;
  printf("现在 %d×%d，%d%%\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), now);
  return now == percent ? 0 : 91;
}

static int plain(wchar_t *line) {
  HANDLE own, low;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &own)) return fail("查自己的权限");
  if (!CreateRestrictedToken(own, LUA_TOKEN, 0, NULL, 0, NULL, 0, NULL, &low)) return fail("去掉管理员权限");
  BYTE sid[SECURITY_MAX_SID_SIZE], user[256];
  DWORD size = sizeof sid;
  CreateWellKnownSid(WinMediumLabelSid, NULL, sid, &size);
  TOKEN_MANDATORY_LABEL label = {{sid, SE_GROUP_INTEGRITY}};
  if (!SetTokenInformation(low, TokenIntegrityLevel, &label, sizeof label + size)) return fail("降到普通级别");
  // 新建的东西归用户自己，不然连自己开的进程都管不了。
  if (!GetTokenInformation(own, TokenUser, user, sizeof user, &size)) return fail("查用户");
  PSID me = ((TOKEN_USER *)user)->User.Sid;
  TOKEN_OWNER owner = {me};
  if (!SetTokenInformation(low, TokenOwner, &owner, sizeof owner)) return fail("换主人");
  TOKEN_DEFAULT_DACL list = {0};
  EXPLICIT_ACCESSW allow = {GENERIC_ALL, SET_ACCESS, NO_INHERITANCE,
                            {NULL, NO_MULTIPLE_TRUSTEE, TRUSTEE_IS_SID, TRUSTEE_IS_USER, (LPWSTR)me}};
  if (SetEntriesInAclW(1, &allow, NULL, &list.DefaultDacl)) return fail("准备名单");
  if (!SetTokenInformation(low, TokenDefaultDacl, &list, sizeof list)) return fail("换名单");
  STARTUPINFOW start = {.cb = sizeof start, .dwFlags = STARTF_USESTDHANDLES,
                        .hStdInput = GetStdHandle(STD_INPUT_HANDLE), .hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE),
                        .hStdError = GetStdHandle(STD_ERROR_HANDLE)};
  PROCESS_INFORMATION made;
  if (!CreateProcessAsUserW(low, NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &start, &made)) return fail("运行");
  WaitForSingleObject(made.hProcess, INFINITE);
  DWORD code = 0;
  GetExitCodeProcess(made.hProcess, &code);
  return code;
}

int wmain(int count, wchar_t **words) {
  SetConsoleOutputCP(CP_UTF8);
  if (count == 3 && !wcscmp(words[1], L"scale")) return scale(_wtoi(words[2]));
  // 命令行原样交过去，引号不用重新加。
  wchar_t *rest = wcsstr(GetCommandLineW(), L" plain ");
  if (count > 2 && !wcscmp(words[1], L"plain") && rest) return plain(rest + 7);
  fprintf(stderr, "stage scale 150 | stage plain <命令行>\n");
  return 2;
}
