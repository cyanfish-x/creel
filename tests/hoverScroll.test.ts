import { expect, test } from "bun:test";
import {
  findScrollableAncestor,
  isScrollableElement,
  type ScrollOverflow,
  type ScrollableLike,
} from "../src/hoverScroll";

type MockEl = ScrollableLike & { name: string; style: ScrollOverflow };

function make(
  name: string,
  overflowY: string,
  scrollHeight: number,
  clientHeight: number,
  parentElement: MockEl | null = null,
  overflowX = "visible",
  scrollWidth = 100,
  clientWidth = 100,
): MockEl {
  return {
    name,
    clientWidth,
    clientHeight,
    scrollWidth,
    scrollHeight,
    parentElement,
    style: { overflowX, overflowY },
  };
}

test("findScrollableAncestor 仅命中最近一个真正溢出的可滚动容器", () => {
  const outer = make("outer", "auto", 800, 400);
  const nonOverflowInner = make("inner-fit", "auto", 200, 200, outer);
  const leafInNonOverflow = make("leaf-a", "visible", 20, 20, nonOverflowInner);
  const overflowInner = make("inner-scroll", "auto", 500, 120, outer);
  const leafInOverflow = make("leaf-b", "visible", 20, 20, overflowInner);
  const xOnly = make("x-scroll", "hidden", 100, 100, outer, "auto", 300, 120);

  expect(findScrollableAncestor(leafInOverflow, (e) => e.style)?.name).toBe(
    "inner-scroll",
  );
  expect(findScrollableAncestor(leafInNonOverflow, (e) => e.style)?.name).toBe(
    "outer",
  );
  expect(findScrollableAncestor(xOnly, (e) => e.style)?.name).toBe("x-scroll");
  expect(isScrollableElement(nonOverflowInner, nonOverflowInner.style)).toBe(
    false,
  );
  // 1px 亚像素舍入误差不应被视为可滚动溢出
  const subpixel = make("subpixel", "auto", 201, 200);
  expect(isScrollableElement(subpixel, subpixel.style)).toBe(false);
});
