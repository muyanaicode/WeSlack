import type { ReactElement } from "react";
import NumberFlow, { usePrefersReducedMotion } from "@number-flow/react";

export function LiveMetricNumber({
  value,
  prefix,
  suffix,
  className = "",
  ariaLabel,
}: {
  value: number;
  prefix?: string;
  suffix?: string;
  className?: string;
  ariaLabel?: string;
}): ReactElement {
  const prefersReducedMotion = usePrefersReducedMotion();
  const safeValue = Number.isFinite(value) ? value : 0;

  return (
    <span
      className={`ws-live-number mono ${className}`.trim()}
      aria-label={ariaLabel}
    >
      <NumberFlow
        value={safeValue}
        prefix={prefix}
        suffix={suffix}
        locales="zh-CN"
        respectMotionPreference
        animated={!prefersReducedMotion}
        isolate
      />
    </span>
  );
}
