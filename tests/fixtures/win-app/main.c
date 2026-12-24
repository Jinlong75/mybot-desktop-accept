// Windows 版助手的测试台。点了什么、填了什么都写进 app.log。
// 编译：x86_64-w64-mingw32-gcc -municode -mwindows -o lab.exe main.c（或者 cl /utf-8 main.c user32.lib gdi32.lib）
#include <stdio.h>
#include <windows.h>

enum { TITLE = 2, NOTE = 4, SECRET = 6, PIN_TOP = 7, SEND = 8, WIPE = 9, PEOPLE = 10, COUNT = 11, NEW = 20, ALL = 21 };
static HWND note, people, counter;
static int sent;

static void say(const wchar_t *text) {
  FILE *out = _wfopen(L"app.log", L"a, ccs=UTF-8");
  if (!out) return;
  fwprintf(out, L"%ls\n", text);
  fclose(out);
}
static int top = 10;
static HWND add(HWND in, const wchar_t *kind, const wchar_t *text, DWORD style, int height, int id) {
  HWND made = CreateWindowExW(0, kind, text, WS_CHILD | WS_VISIBLE | style, 10, top, 300, height, in,
                              (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
  top += height + 8;
  return made;
}
static LRESULT CALLBACK proc(HWND window, UINT message, WPARAM w, LPARAM l) {
  wchar_t line[400], text[300];
  switch (message) {
  case WM_CREATE:
    add(window, L"STATIC", L"标题", 0, 20, 1);
    add(window, L"EDIT", L"", WS_BORDER | WS_TABSTOP, 24, TITLE);
    add(window, L"STATIC", L"正文", 0, 20, 3);
    note = add(window, L"EDIT", L"原来的字", WS_BORDER | ES_MULTILINE | WS_VSCROLL | ES_WANTRETURN | WS_TABSTOP, 80, NOTE);
    add(window, L"STATIC", L"密码", 0, 20, 5);
    add(window, L"EDIT", L"hunter2", WS_BORDER | ES_PASSWORD | WS_TABSTOP, 24, SECRET);
    add(window, L"BUTTON", L"置顶", BS_AUTOCHECKBOX | WS_TABSTOP, 24, PIN_TOP);
    add(window, L"BUTTON", L"发送", WS_TABSTOP, 28, SEND);
    add(window, L"BUTTON", L"删除全部", WS_TABSTOP, 28, WIPE);
    people = add(window, L"LISTBOX", L"联系人", WS_BORDER | LBS_NOTIFY | WS_VSCROLL | WS_TABSTOP, 80, PEOPLE);
    for (int i = 1; i <= 60; i++) {
      swprintf(text, 300, L"联系人 %d", i);
      SendMessageW(people, LB_ADDSTRING, 0, (LPARAM)text);
    }
    counter = add(window, L"STATIC", L"还没点", 0, 20, COUNT);
    return 0;
  case WM_COMMAND:
    switch (LOWORD(w)) {
    case SEND:
      GetWindowTextW(note, text, 300);
      swprintf(line, 400, L"sent %d", ++sent);
      SetWindowTextW(counter, line);
      say(line);
      break;
    case WIPE:
      swprintf(line, 400, L"dialog %d", MessageBoxW(window, L"真的要永久删除吗？", L"删除", MB_OKCANCEL | MB_DEFBUTTON2));
      say(line);
      break;
    case PIN_TOP: say(IsDlgButtonChecked(window, PIN_TOP) ? L"pin on" : L"pin off"); break;
    case NEW: say(L"menu new"); break;
    case ALL: say(L"menu all"); break;
    case PEOPLE:
      if (HIWORD(w) == LBN_SELCHANGE) {
        swprintf(line, 400, L"pick %d", (int)SendMessageW(people, LB_GETCURSEL, 0, 0) + 1);
        say(line);
      }
      if (HIWORD(w) == LBN_DBLCLK) say(L"double");
      break;
    }
    return 0;
  case WM_CONTEXTMENU: say(L"context"); return 0;
  case WM_DESTROY: PostQuitMessage(0); return 0;
  }
  return DefWindowProcW(window, message, w, l);
}
int WINAPI wWinMain(HINSTANCE own, HINSTANCE before, LPWSTR line, int show) {
  (void)before;
  (void)line;
  WNDCLASSW kind = {0};
  kind.lpfnWndProc = proc;
  kind.hInstance = own;
  kind.hCursor = LoadCursor(NULL, IDC_ARROW);
  kind.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
  kind.lpszClassName = L"MyBotLab";
  RegisterClassW(&kind);
  HMENU bar = CreateMenu(), file = CreatePopupMenu();
  AppendMenuW(file, 0, NEW, L"新建(&N)");
  AppendMenuW(file, 0, ALL, L"发送给所有人");
  AppendMenuW(bar, MF_POPUP, (UINT_PTR)file, L"文件(&F)");
  HWND window = CreateWindowExW(0, L"MyBotLab", L"测试台", WS_OVERLAPPEDWINDOW, 100, 60, 360, 620, NULL, bar, own, NULL);
  ShowWindow(window, show);
  MSG message;
  while (GetMessageW(&message, NULL, 0, 0)) {
    if (IsDialogMessageW(window, &message)) continue;
    TranslateMessage(&message);
    DispatchMessageW(&message);
  }
  return 0;
}
