import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Annotation, AnnotationColor, HighlightColor } from "../lib/api";
import { COLORS, COLOR_ORDER } from "../lib/anchor";

/** Place a fixed-position box above (or below) a viewport rect, clamped to the window. */
function usePlacement(rect: DOMRect, gap = 10) {
  const ref = useRef<HTMLDivElement>(null);
  // opacity, not visibility:hidden: hidden elements cannot take autoFocus.
  const [style, setStyle] = useState<React.CSSProperties>({ opacity: 0 });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const margin = 8;
    let top = rect.top - height - gap;
    if (top < margin) top = rect.bottom + gap;
    top = Math.min(top, window.innerHeight - height - margin);
    let left = rect.left + rect.width / 2 - width / 2;
    left = Math.max(margin, Math.min(left, window.innerWidth - width - margin));
    setStyle({ top, left });
  }, [rect, gap]);
  return { ref, style };
}

function ColorDots({ value, onPick }: { value?: AnnotationColor; onPick(c: HighlightColor): void }) {
  return (
    <div className="color-dots">
      {COLOR_ORDER.map((c) => (
        <button
          key={c}
          className={`dot${value === c ? " active" : ""}`}
          style={{ background: COLORS[c] }}
          title={c}
          onClick={() => onPick(c)}
        />
      ))}
    </div>
  );
}

export function SelectionToolbar(props: {
  rect: DOMRect;
  onHighlight(color: HighlightColor): void;
  onNote(): void;
  onCopy(): void;
}) {
  const { ref, style } = usePlacement(props.rect);
  return (
    <div ref={ref} className="popover toolbar" style={style} onPointerDown={(e) => e.preventDefault()}>
      <ColorDots onPick={props.onHighlight} />
      <span className="sep" />
      <button className="text-btn" onClick={props.onNote}>写批注</button>
      <button className="text-btn" onClick={props.onCopy}>复制</button>
    </div>
  );
}

export function AnnotationEditor(props: {
  annotation: Annotation;
  rect: DOMRect;
  autoFocus?: boolean;
  onChange(patch: Partial<Pick<Annotation, "note" | "color">>): void;
  onDelete(): void;
  onClose(): void;
}) {
  const { annotation: a } = props;
  const { ref, style } = usePlacement(props.rect);
  const [note, setNote] = useState(a.note);
  const dirty = note !== a.note;

  const save = () => {
    if (dirty) props.onChange({ note });
    props.onClose();
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") props.onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [props]);

  return (
    <>
    <div className="backdrop" onClick={save} />
    <div ref={ref} className="popover editor" style={style}>
      <blockquote className="quote" style={{ borderColor: a.color === "none" ? "var(--line)" : COLORS[a.color] }}>
        {a.quote.length > 160 ? a.quote.slice(0, 160) + "…" : a.quote}
      </blockquote>
      <textarea
        value={note}
        autoFocus={props.autoFocus}
        placeholder="写下你的想法…"
        rows={4}
        onChange={(e) => setNote(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) save();
        }}
      />
      <div className="editor-actions">
        <ColorDots value={a.color} onPick={(color) => props.onChange({ color })} />
        <span className="grow" />
        <button className="text-btn danger" onClick={props.onDelete}>删除</button>
        <button className="text-btn primary" onClick={save}>{dirty ? "保存" : "完成"}</button>
      </div>
    </div>
    </>
  );
}
