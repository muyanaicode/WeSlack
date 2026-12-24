import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
} from "react";

const BAR_COUNT = 28;
const VIEWBOX_W = BAR_COUNT * 4;
const VIEWBOX_H = 28;
const SPEED_OPTIONS = [1, 1.5, 2] as const;

export interface VoiceClipPlayerProps {
  messageId: string;
  durationMs: number;
  transcript?: string;
  audioSrc?: string | null;
  engineLabel?: string;
  transcribing?: boolean;
  onRequestTranscribe?: () => void;
}

function buildWaveformHeights(seed: string): number[] {
  let hash = 2166136261;
  for (let i = 0; i < seed.length; i += 1) {
    hash ^= seed.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  const bars: number[] = [];
  for (let i = 0; i < BAR_COUNT; i += 1) {
    hash ^= i * 2654435761;
    hash = Math.imul(hash, 16777619);
    const wave = Math.sin((i / BAR_COUNT) * Math.PI * 2.4) * 0.28 + 0.52;
    const jitter = ((hash >>> 0) % 100) / 100;
    const ratio = Math.max(0.22, Math.min(0.96, wave * 0.65 + jitter * 0.42));
    bars.push(Math.round(ratio * (VIEWBOX_H - 4)));
  }
  return bars;
}

function formatSeconds(sec: number): string {
  const safe = Math.max(0, Math.floor(Number.isFinite(sec) ? sec : 0));
  const mins = Math.floor(safe / 60);
  const rem = safe % 60;
  return `${mins}:${rem.toString().padStart(2, "0")}`;
}

export function VoiceClipPlayer({
  messageId,
  durationMs,
  transcript = "",
  audioSrc = null,
  engineLabel,
  transcribing = false,
  onRequestTranscribe,
}: VoiceClipPlayerProps): ReactElement {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const waveformRef = useRef<HTMLDivElement | null>(null);
  const [playing, setPlaying] = useState(false);
  const [currentSec, setCurrentSec] = useState(0);
  const [measuredSec, setMeasuredSec] = useState(() => Math.max(0, durationMs / 1000));
  const [speedIdx, setSpeedIdx] = useState(0);
  const [audioFailed, setAudioFailed] = useState(false);
  const [transcriptOpen, setTranscriptOpen] = useState(() => !audioSrc && transcript.trim().length > 0);

  const bars = useMemo(() => buildWaveformHeights(messageId || transcript || "voice"), [messageId, transcript]);
  const hasPlayableAudio = Boolean(audioSrc) && !audioFailed;
  const totalSec = measuredSec > 0 ? measuredSec : Math.max(0, durationMs / 1000);
  const progressRatio = totalSec > 0 ? Math.max(0, Math.min(1, currentSec / totalSec)) : 0;
  const progressPct = Math.round(progressRatio * 100);
  const activeBarCount = Math.round(progressRatio * BAR_COUNT);
  const speed = SPEED_OPTIONS[speedIdx];

  useEffect(() => {
    setMeasuredSec(Math.max(0, durationMs / 1000));
  }, [durationMs]);

  useEffect(() => {
    setAudioFailed(false);
    setPlaying(false);
    setCurrentSec(0);
  }, [audioSrc]);

  useEffect(() => {
    const el = audioRef.current;
    if (el) {
      el.playbackRate = speed;
    }
  }, [speed]);

  const seekToRatio = (nextRatio: number) => {
    const clamped = Math.max(0, Math.min(1, nextRatio));
    if (totalSec <= 0) return;
    const nextSec = clamped * totalSec;
    setCurrentSec(nextSec);
    if (audioRef.current) {
      audioRef.current.currentTime = nextSec;
    }
  };

  const handleTogglePlay = async () => {
    const el = audioRef.current;
    if (!el || !hasPlayableAudio) return;
    if (el.paused) {
      try {
        el.playbackRate = speed;
        await el.play();
        setPlaying(true);
      } catch (err) {
        console.warn("[VoiceClipPlayer] audio playback blocked or failed:", err);
        setPlaying(false);
      }
    } else {
      el.pause();
      setPlaying(false);
    }
  };

  const handleCycleSpeed = () => {
    setSpeedIdx((prev) => (prev + 1) % SPEED_OPTIONS.length);
  };

  const handleWaveformClick = (ev: MouseEvent<HTMLDivElement>) => {
    if (!hasPlayableAudio || !waveformRef.current) return;
    const rect = waveformRef.current.getBoundingClientRect();
    if (rect.width <= 0) return;
    seekToRatio((ev.clientX - rect.left) / rect.width);
  };

  const handleSliderKeyDown = (ev: KeyboardEvent<HTMLDivElement>) => {
    if (!hasPlayableAudio) return;
    const step = ev.shiftKey ? 0.1 : 0.05;
    if (ev.key === "ArrowRight") {
      ev.preventDefault();
      seekToRatio(progressRatio + step);
    } else if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      seekToRatio(progressRatio - step);
    } else if (ev.key === "Home") {
      ev.preventDefault();
      seekToRatio(0);
    } else if (ev.key === "End") {
      ev.preventDefault();
      seekToRatio(1);
    } else if (ev.key === " " || ev.key === "Enter") {
      ev.preventDefault();
      void handleTogglePlay();
    }
  };

  const cleanTranscript = transcript.trim();

  return (
    <div className="voice-clip-player" data-testid={`voice-clip-${messageId}`}>
      {hasPlayableAudio && audioSrc && (
        <audio
          ref={audioRef}
          src={audioSrc}
          preload="metadata"
          onLoadedMetadata={(ev) => {
            const d = ev.currentTarget.duration;
            if (Number.isFinite(d) && d > 0) setMeasuredSec(d);
          }}
          onTimeUpdate={(ev) => setCurrentSec(ev.currentTarget.currentTime)}
          onEnded={() => {
            setPlaying(false);
            setCurrentSec(0);
          }}
          onPause={() => setPlaying(false)}
          onPlay={() => setPlaying(true)}
          onError={() => {
            console.warn("[VoiceClipPlayer] audio source failed to load:", messageId);
            setAudioFailed(true);
            setPlaying(false);
          }}
        />
      )}

      <div className="voice-clip-controls">
        {hasPlayableAudio ? (
          <button
            type="button"
            className="btn btn-compact voice-play-btn"
            aria-label={playing ? "暂停语音" : "播放语音"}
            onClick={() => void handleTogglePlay()}
          >
            {playing ? (
              <svg width={16} height={16} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                <rect x="6" y="5" width="4" height="14" rx="1" />
                <rect x="14" y="5" width="4" height="14" rx="1" />
              </svg>
            ) : (
              <svg width={16} height={16} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                <path d="M8 5.14v13.72a1 1 0 0 0 1.52.85l10.29-6.86a1 1 0 0 0 0-1.7L9.52 4.29A1 1 0 0 0 8 5.14Z" />
              </svg>
            )}
          </button>
        ) : (
          <span className="tag-badge">语音</span>
        )}

        <div
          ref={waveformRef}
          className={`voice-waveform ${hasPlayableAudio ? "voice-waveform-interactive" : "voice-waveform-static"}`}
          role="slider"
          tabIndex={hasPlayableAudio ? 0 : -1}
          aria-label="语音播放进度"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={progressPct}
          aria-valuetext={`${formatSeconds(currentSec)} / ${formatSeconds(totalSec)}`}
          aria-disabled={!hasPlayableAudio}
          onClick={handleWaveformClick}
          onKeyDown={handleSliderKeyDown}
        >
          <svg
            viewBox={`0 0 ${VIEWBOX_W} ${VIEWBOX_H}`}
            preserveAspectRatio="none"
            className="voice-waveform-svg"
            aria-hidden="true"
          >
            {bars.map((height, idx) => (
              <rect
                key={`bar-${idx}`}
                x={idx * 4 + 0.75}
                y={(VIEWBOX_H - height) / 2}
                width={2.5}
                height={height}
                rx={1.25}
                className={
                  hasPlayableAudio && idx < activeBarCount
                    ? "voice-bar voice-bar-active"
                    : "voice-bar voice-bar-idle"
                }
              />
            ))}
          </svg>
        </div>

        <span className="mono voice-duration">
          {hasPlayableAudio ? `${formatSeconds(currentSec)} / ${formatSeconds(totalSec)}` : formatSeconds(totalSec)}
        </span>

        {hasPlayableAudio && (
          <button
            type="button"
            className="btn btn-compact voice-speed-btn mono"
            aria-label={`播放倍速 ${speed} 倍，点击切换`}
            onClick={handleCycleSpeed}
          >
            {speed}×
          </button>
        )}

        {!hasPlayableAudio && onRequestTranscribe && (
          <button
            type="button"
            className="btn btn-compact"
            disabled={transcribing}
            onClick={onRequestTranscribe}
          >
            {transcribing ? "转写中" : "离线转写"}
          </button>
        )}

        {cleanTranscript && (
          <button
            type="button"
            className="btn btn-compact voice-transcript-toggle"
            aria-expanded={transcriptOpen}
            onClick={() => setTranscriptOpen((prev) => !prev)}
          >
            {transcriptOpen ? "收起转写" : "查看转写"}
          </button>
        )}
      </div>

      {audioFailed && (
        <p className="muted-copy">本地音频文件暂不可读，已切换为转写文字查看。</p>
      )}

      {cleanTranscript && transcriptOpen && (
        <div className="voice-transcript">
          <p className="body-copy">{cleanTranscript}</p>
          {engineLabel && <span className="muted-copy">{engineLabel}</span>}
        </div>
      )}
    </div>
  );
}
