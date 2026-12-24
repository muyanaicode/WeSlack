import { useLayoutEffect, useState, type ReactElement, type ReactNode } from "react";
import {
  autoUpdate,
  flip,
  FloatingFocusManager,
  FloatingPortal,
  offset,
  shift,
  useClick,
  useDismiss,
  useFloating,
  useFocus,
  useHover,
  useInteractions,
  useRole,
  type Placement,
} from "@floating-ui/react";

function useRefFloatingPosition(
  el: HTMLElement | null,
  x: number,
  y: number,
  strategy: string,
  open: boolean,
): void {
  useLayoutEffect(() => {
    if (!el || !open) return;
    el.style.position = strategy;
    el.style.insetInlineStart = `${Math.round(x)}px`;
    el.style.insetBlockStart = `${Math.round(y)}px`;
  }, [el, x, y, strategy, open]);
}

export function ContextualTooltip({
  content,
  placement = "top",
  children,
}: {
  content: ReactNode;
  placement?: Placement;
  children: ReactElement;
}): ReactElement {
  const [open, setOpen] = useState(false);

  const { refs, x, y, strategy, context } = useFloating({
    open,
    onOpenChange: setOpen,
    placement,
    whileElementsMounted: autoUpdate,
    middleware: [offset(8), flip(), shift({ padding: 8 })],
  });

  useRefFloatingPosition(refs.floating.current, x, y, strategy, open);

  const hover = useHover(context, { move: false, delay: { open: 120, close: 60 } });
  const focus = useFocus(context);
  const dismiss = useDismiss(context);
  const role = useRole(context, { role: "tooltip" });
  const { getReferenceProps, getFloatingProps } = useInteractions([hover, focus, dismiss, role]);

  return (
    <>
      <span
        ref={refs.setReference}
        className="ws-tooltip-anchor"
        {...getReferenceProps()}
      >
        {children}
      </span>
      {open && (
        <FloatingPortal>
          <div
            ref={refs.setFloating}
            className="ws-floating-tooltip"
            {...getFloatingProps()}
          >
            {content}
          </div>
        </FloatingPortal>
      )}
    </>
  );
}

export function ContextualPopover({
  triggerLabel,
  triggerClassName = "btn btn-compact",
  triggerContent,
  ariaLabel,
  placement = "bottom-start",
  open: controlledOpen,
  onOpenChange,
  children,
}: {
  triggerLabel?: string;
  triggerClassName?: string;
  triggerContent: ReactNode;
  ariaLabel: string;
  placement?: Placement;
  open?: boolean;
  onOpenChange?: (next: boolean) => void;
  children: (close: () => void) => ReactNode;
}): ReactElement {
  const [internalOpen, setInternalOpen] = useState(false);
  const isOpen = controlledOpen ?? internalOpen;
  const setOpen = (next: boolean) => {
    if (onOpenChange) onOpenChange(next);
    else setInternalOpen(next);
  };

  const { refs, x, y, strategy, context } = useFloating({
    open: isOpen,
    onOpenChange: setOpen,
    placement,
    whileElementsMounted: autoUpdate,
    middleware: [offset(6), flip(), shift({ padding: 10 })],
  });

  useRefFloatingPosition(refs.floating.current, x, y, strategy, isOpen);

  const click = useClick(context);
  const dismiss = useDismiss(context);
  const role = useRole(context);
  const { getReferenceProps, getFloatingProps } = useInteractions([click, dismiss, role]);

  return (
    <>
      <button
        ref={refs.setReference}
        type="button"
        className={triggerClassName}
        aria-label={triggerLabel}
        aria-expanded={isOpen}
        {...getReferenceProps()}
      >
        {triggerContent}
      </button>
      {isOpen && (
        <FloatingPortal>
          <FloatingFocusManager context={context} modal={false}>
            <div
              ref={refs.setFloating}
              className="ws-floating-popover"
              aria-label={ariaLabel}
              {...getFloatingProps()}
            >
              {children(() => setOpen(false))}
            </div>
          </FloatingFocusManager>
        </FloatingPortal>
      )}
    </>
  );
}
