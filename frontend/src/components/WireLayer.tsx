import { useEffect, useRef, useState } from "react";
import { createBezierPath } from "../lib";
import type { WireSpec } from "../lib";

interface Point {
  x: number;
  y: number;
}

function isRightSocket(el: Element): boolean {
  return el.classList.contains("socket-right");
}
function isLeftSocket(el: Element): boolean {
  return el.classList.contains("socket-left");
}

/** 从右插孔拖出、放到左插孔视为合法连接 */
function isValidPair(a: Element, b: Element): boolean {
  if (a === b) return false;
  const aCard = a.closest(".node-card");
  const bCard = b.closest(".node-card");
  if (aCard && bCard && aCard === bCard) return false;
  return (
    (isRightSocket(a) && isLeftSocket(b)) ||
    (isLeftSocket(a) && isRightSocket(b))
  );
}

export default function WireLayer({
  wires,
  svgRef,
  onConnect,
  onWireClick,
  selectedWireId,
}: {
  wires: WireSpec[];
  svgRef: React.RefObject<SVGSVGElement | null>;
  onConnect: (fromSocketId: string, toSocketId: string) => void;
  onWireClick: (wireId: string) => void;
  selectedWireId: string | null;
}) {
  const [temp, setTemp] = useState<{ from: Point; to: Point } | null>(null);
  const dragRef = useRef<{
    sourceEl: Element;
    sourceIsRight: boolean;
    hoverEl: Element | null;
  } | null>(null);
  const onConnectRef = useRef(onConnect);
  onConnectRef.current = onConnect;
  const hoveredSocketsRef = useRef<Set<Element>>(new Set());
  const [, forceRender] = useState(0);

  // 每次路由变化后重算连线坐标，并清理可能因连线删除残留的 .connected 样式。
  useEffect(() => {
    for (const el of hoveredSocketsRef.current) {
      el.classList.remove("connected");
    }
    hoveredSocketsRef.current.clear();
    forceRender((v) => v + 1);
  }, [wires]);

  useEffect(() => {
    const hovered = hoveredSocketsRef.current;
    return () => {
      for (const el of hovered) {
        el.classList.remove("connected");
      }
      hovered.clear();
    };
  }, []);

  // 监听拓扑容器尺寸/子元素变化（如卡片展开/收起），自动重绘连线。
  useEffect(() => {
    const container = svgRef.current?.parentElement;
    if (!container) return;

    let raf: number | null = null;
    const schedule = () => {
      if (raf != null) return;
      raf = requestAnimationFrame(() => {
        raf = null;
        forceRender((v) => v + 1);
      });
    };

    const ro = new ResizeObserver(schedule);
    ro.observe(container);
    for (const child of container.querySelectorAll(".node-card")) {
      ro.observe(child);
    }

    const mo = new MutationObserver((mutations) => {
      const svg = svgRef.current;
      let relevant = false;
      for (const m of mutations) {
        // 忽略自身 SVG 图层内的连线/临时线重绘，避免自触发无限调度。
        if (svg && (m.target === svg || svg.contains(m.target))) {
          continue;
        }
        relevant = true;
        for (const node of m.addedNodes) {
          if (node instanceof Element) {
            if (node.classList.contains("node-card")) {
              ro.observe(node);
            }
            for (const nested of node.querySelectorAll(".node-card")) {
              ro.observe(nested);
            }
          }
        }
      }
      if (relevant) {
        schedule();
      }
    });
    mo.observe(container, { childList: true, subtree: true });

    return () => {
      ro.disconnect();
      mo.disconnect();
      if (raf != null) cancelAnimationFrame(raf);
    };
  }, [svgRef]);

  function socketCenter(el: Element, svgRect: DOMRect): Point {
    const rect = el.getBoundingClientRect();
    return {
      x: rect.left + rect.width / 2 - svgRect.left,
      y: rect.top + rect.height / 2 - svgRect.top,
    };
  }

  /** 磁吸命中测试：优先精确命中插孔，其次回退到 22px 半径内最近的有效目标插孔。 */
  function findSnapTarget(
    sourceEl: Element,
    clientX: number,
    clientY: number,
  ): Element | null {
    const hit = document.elementFromPoint(clientX, clientY)?.closest(".socket") ?? null;
    if (hit && isValidPair(sourceEl, hit)) {
      return hit;
    }
    const SNAP_RADIUS_PX = 22;
    let best: Element | null = null;
    let bestDist = SNAP_RADIUS_PX;
    for (const el of document.querySelectorAll("[data-socket-id].socket")) {
      if (!isValidPair(sourceEl, el)) continue;
      const rect = el.getBoundingClientRect();
      const dist = Math.hypot(
        clientX - (rect.left + rect.width / 2),
        clientY - (rect.top + rect.height / 2),
      );
      if (dist <= bestDist) {
        bestDist = dist;
        best = el;
      }
    }
    return best;
  }

  // 事件：在 SVG 的父容器（拓扑视口）上做事件委托，捕获插孔拖拽与连线点击
  useEffect(() => {
    const container = svgRef.current?.parentElement;
    if (!container) return;

    function onPointerDown(e: PointerEvent) {
      if (e.pointerType === "mouse" && e.button !== 0) return;
      const target = (e.target as Element | null)?.closest(".socket") ?? null;
      if (!target || !svgRef.current) return;
      e.preventDefault();
      e.stopPropagation();
      const svgRect = svgRef.current.getBoundingClientRect();
      const p1 = socketCenter(target, svgRect);
      dragRef.current = {
        sourceEl: target,
        sourceIsRight: isRightSocket(target),
        hoverEl: null,
      };
      setTemp({
        from: p1,
        to: { x: e.clientX - svgRect.left, y: e.clientY - svgRect.top },
      });
    }

    container.addEventListener("pointerdown", onPointerDown);
    return () => container.removeEventListener("pointerdown", onPointerDown);
  }, [svgRef]);

  // 全局指针移动与松开：绘制临时连线 + 吸附
  // 注意：
  // 1) 必须使用 pointer 事件而非 mouse 事件（pointerdown preventDefault 会抑制兼容 mouse 事件）。
  // 2) 通过 onConnectRef 读取最新回调，避免依赖 onConnect 导致 30Hz 电平刷新触发 cleanup 误取消拖拽。
  useEffect(() => {
    function onMove(e: PointerEvent) {
      const drag = dragRef.current;
      if (!drag || !svgRef.current) return;
      const svgRect = svgRef.current.getBoundingClientRect();
      const p1 = socketCenter(drag.sourceEl, svgRect);

      const hover = findSnapTarget(drag.sourceEl, e.clientX, e.clientY);
      if (drag.hoverEl && drag.hoverEl !== hover) {
        drag.hoverEl.classList.remove("snap-target");
      }
      drag.hoverEl = hover;
      if (hover) hover.classList.add("snap-target");

      let targetX = e.clientX - svgRect.left;
      let targetY = e.clientY - svgRect.top;
      if (hover) {
        const hp = socketCenter(hover, svgRect);
        targetX = hp.x;
        targetY = hp.y;
      }
      setTemp({ from: p1, to: { x: targetX, y: targetY } });
    }

    function cancelDrag() {
      const drag = dragRef.current;
      if (!drag) return;
      if (drag.hoverEl) drag.hoverEl.classList.remove("snap-target");
      dragRef.current = null;
      setTemp(null);
    }

    function onUp(e: PointerEvent) {
      const drag = dragRef.current;
      if (!drag) return;
      const target = findSnapTarget(drag.sourceEl, e.clientX, e.clientY) ?? drag.hoverEl;
      if (target && isValidPair(drag.sourceEl, target)) {
        const fromEl = drag.sourceIsRight ? drag.sourceEl : target;
        const toEl = drag.sourceIsRight ? target : drag.sourceEl;
        const fromId = fromEl.getAttribute("data-socket-id");
        const toId = toEl.getAttribute("data-socket-id");
        if (fromId && toId) onConnectRef.current(fromId, toId);
      }
      cancelDrag();
    }

    document.addEventListener("pointermove", onMove);
    document.addEventListener("pointerup", onUp);
    document.addEventListener("pointercancel", cancelDrag);
    window.addEventListener("blur", cancelDrag);
    return () => {
      document.removeEventListener("pointermove", onMove);
      document.removeEventListener("pointerup", onUp);
      document.removeEventListener("pointercancel", cancelDrag);
      window.removeEventListener("blur", cancelDrag);
      cancelDrag();
    };
  }, [svgRef]);

  return (
    <svg ref={svgRef} className="wires-svg-layer">
      {wires.map((wire) => {
        const fromEl = document.querySelector(
          `[data-socket-id="${CSS.escape(wire.fromSocketId)}"]`,
        );
        const toEl = document.querySelector(
          `[data-socket-id="${CSS.escape(wire.toSocketId)}"]`,
        );
        if (!fromEl || !toEl || !svgRef.current) return null;
        const svgRect = svgRef.current.getBoundingClientRect();
        const p1 = socketCenter(fromEl, svgRect);
        const p2 = socketCenter(toEl, svgRect);
        const d = createBezierPath(p1.x, p1.y, p2.x, p2.y);
        const cls = `wire ${wire.enabled ? "" : "wire-disabled"} ${
          selectedWireId === wire.id ? "selected" : ""
        }`;
        return (
          <path
            key={wire.id}
            className={cls}
            d={d}
            data-wire-id={wire.id}
            onClick={(e) => {
              e.stopPropagation();
              onWireClick(wire.id);
            }}
            onMouseEnter={() => {
              fromEl.classList.add("connected");
              toEl.classList.add("connected");
              hoveredSocketsRef.current.add(fromEl);
              hoveredSocketsRef.current.add(toEl);
            }}
            onMouseLeave={() => {
              fromEl.classList.remove("connected");
              toEl.classList.remove("connected");
              hoveredSocketsRef.current.delete(fromEl);
              hoveredSocketsRef.current.delete(toEl);
            }}
          />
        );
      })}

      {temp && (
        <path
          className="temp-wire"
          d={createBezierPath(temp.from.x, temp.from.y, temp.to.x, temp.to.y)}
        />
      )}
    </svg>
  );
}
