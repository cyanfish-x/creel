import { expect, test } from "bun:test";
import { browserAddress, newerPage, type PageState } from "../src/browser";
import { activeTabId, closeProjectTabs, closeTab, initialDockState, openBrowserTab, visibleTabs } from "../src/dock";

test("browser tabs share the project, keep chat selections and retire closed ids", () => {
  const a = {projectId: 1, chatId: "a"};
  const b = {...a, chatId: "b"};
  const c = {...a, projectId: 2};
  let state = openBrowserTab(initialDockState(), a);
  const first = activeTabId(state,a)!;
  state = openBrowserTab(state,b);
  const second = activeTabId(state,b)!;
  expect(first).not.toBe(second);
  expect(activeTabId(state,a)).toBe(first);
  expect(visibleTabs(state,b)).toHaveLength(2);
  expect(visibleTabs(state,c)).toHaveLength(0);
  state = openBrowserTab(closeTab(state,b,first),a);
  expect(activeTabId(state,a)).not.toBe(first);
  state = closeProjectTabs(openBrowserTab(state,c),1);
  expect(state.tabs).toHaveLength(1);
  expect(visibleTabs(state,c)).toHaveLength(1);
});

test("address parsing keeps explicit schemes for native policy", () => {
  expect(browserAddress(" localhost:5173/path ")).toBe("http://localhost:5173/path");
  expect(browserAddress("[::1]:1420")).toBe("http://[::1]:1420/");
  expect(browserAddress("site.example:443")).toBe("https://site.example/");
  expect(browserAddress("https://localhost")).toBe("https://localhost/");
  expect(browserAddress("file:///C:/test")).toBe("file:///C:/test");
  expect(browserAddress("bad address")).toBe("https://www.bing.com/search?q=bad%20address");
  expect(browserAddress("成都")).toBe("https://www.bing.com/search?q=%E6%88%90%E9%83%BD");
  expect(browserAddress("192.168.1.2:8080")).toBe("http://192.168.1.2:8080/");
  expect(browserAddress("intranet:8080")).toBe("http://intranet:8080/");
  expect(browserAddress("github.com")).toBe("https://github.com/");
  expect(browserAddress("https://")).toBe("");
});

test("late snapshots cannot replace newer revisions or generations", () => {
  const state = (generation:number, revision:number) => ({ generation, revision }) as PageState;
  expect(newerPage(state(2,1), state(1,20))).toBeFalse();
  expect(newerPage(state(2,3), state(2,2))).toBeFalse();
  expect(newerPage(state(2,3), state(2,3))).toBeFalse();
  expect(newerPage(state(2,3), state(3,1))).toBeTrue();
});
