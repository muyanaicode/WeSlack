import { useCallback, useEffect, useState, type KeyboardEvent, type ReactElement } from "react";
import useEmblaCarousel from "embla-carousel-react";
import { IconFolder } from "../../components/Icons";

export interface MediaPreviewSlide {
  id: string;
  title: string;
  kindLabel: string;
  subtitle?: string;
  imageSrc?: string;
}

export function MediaPreviewCarousel({
  slides,
  ariaLabel = "关联媒体与文件预览",
}: {
  slides: MediaPreviewSlide[];
  ariaLabel?: string;
}): ReactElement | null {
  const [reducedMotion, setReducedMotion] = useState(false);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const mq = window.matchMedia("(prefers-reduced-motion: reduce)");
    setReducedMotion(mq.matches);
    const onChange = () => setReducedMotion(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const [emblaRef, emblaApi] = useEmblaCarousel({
    align: "start",
    containScroll: "trimSnaps",
    dragFree: false,
    duration: reducedMotion ? 0 : 20,
  });

  const [selectedIndex, setSelectedIndex] = useState(0);
  const [canPrev, setCanPrev] = useState(false);
  const [canNext, setCanNext] = useState(false);

  const syncState = useCallback(() => {
    if (!emblaApi) return;
    setSelectedIndex(emblaApi.selectedScrollSnap());
    setCanPrev(emblaApi.canScrollPrev());
    setCanNext(emblaApi.canScrollNext());
  }, [emblaApi]);

  useEffect(() => {
    if (!emblaApi) return;
    syncState();
    emblaApi.on("select", syncState);
    emblaApi.on("reInit", syncState);
    return () => {
      emblaApi.off("select", syncState);
      emblaApi.off("reInit", syncState);
    };
  }, [emblaApi, syncState]);

  if (slides.length === 0) return null;

  const handleKeyDown = (ev: KeyboardEvent<HTMLDivElement>) => {
    if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      emblaApi?.scrollPrev();
    } else if (ev.key === "ArrowRight") {
      ev.preventDefault();
      emblaApi?.scrollNext();
    }
  };

  return (
    <div
      className="ws-carousel"
      role="region"
      aria-roledescription="轮播预览"
      aria-label={ariaLabel}
      data-testid="media-preview-carousel"
      tabIndex={0}
      onKeyDown={handleKeyDown}
    >
      <div className="ws-carousel-head">
        <span className="field-label">{ariaLabel}</span>
        <div className="ws-carousel-controls">
          <span className="mono muted-copy" aria-live="polite">
            {selectedIndex + 1} / {slides.length}
          </span>
          {slides.length > 1 && (
            <>
              <button
                type="button"
                className="btn btn-compact ws-carousel-btn"
                aria-label="上一张"
                disabled={!canPrev}
                onClick={() => emblaApi?.scrollPrev()}
              >
                ‹
              </button>
              <button
                type="button"
                className="btn btn-compact ws-carousel-btn"
                aria-label="下一张"
                disabled={!canNext}
                onClick={() => emblaApi?.scrollNext()}
              >
                ›
              </button>
            </>
          )}
        </div>
      </div>

      <div className="ws-carousel-viewport" ref={emblaRef}>
        <div className="ws-carousel-track">
          {slides.map((slide) => (
            <div key={slide.id} className="ws-carousel-slide">
              <div className="ws-media-card">
                {slide.imageSrc ? (
                  <img
                    src={slide.imageSrc}
                    alt={slide.title}
                    className="ws-media-thumb"
                    loading="lazy"
                  />
                ) : (
                  <div className="ws-media-icon-box" aria-hidden="true">
                    <IconFolder size={20} />
                  </div>
                )}
                <div className="ws-media-meta">
                  <span className="tag-badge">{slide.kindLabel}</span>
                  <span className="ws-media-title">{slide.title}</span>
                  {slide.subtitle && (
                    <span className="muted-copy ws-media-sub">{slide.subtitle}</span>
                  )}
                </div>
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
