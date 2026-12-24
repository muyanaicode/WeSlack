import type { MessageSpan, VirtualChannel } from "../types";
import type { MediaPreviewSlide } from "../ui/primitives/index";

const CHANNEL_ORDER_KEY = "weslack_pinned_channel_order_v1";

export function loadChannelOrder(): string[] {
  try {
    const raw = window.localStorage.getItem(CHANNEL_ORDER_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === "string") : [];
  } catch (err) {
    console.warn("[WeSlack] loadChannelOrder failed:", err);
    return [];
  }
}

export function saveChannelOrder(ids: string[]): void {
  try {
    window.localStorage.setItem(CHANNEL_ORDER_KEY, JSON.stringify(ids));
  } catch (err) {
    console.warn("[WeSlack] saveChannelOrder failed:", err);
  }
}

export function applyChannelOrder(channels: VirtualChannel[], orderIds: string[]): VirtualChannel[] {
  if (orderIds.length === 0) return channels;
  const rank = new Map<string, number>();
  orderIds.forEach((id, idx) => rank.set(id, idx));
  return channels.toSorted((a, b) => {
    const ra = rank.has(a.channel_id) ? (rank.get(a.channel_id) as number) : Number.MAX_SAFE_INTEGER;
    const rb = rank.has(b.channel_id) ? (rank.get(b.channel_id) as number) : Number.MAX_SAFE_INTEGER;
    return ra - rb;
  });
}

export const DEFAULT_VISIBLE_CHANNELS = 60;

export function sliceChannelsWithActive(
  list: VirtualChannel[],
  limit: number,
  activeChannelId: string,
): { visible: VirtualChannel[]; remaining: number } {
  if (list.length <= limit) return { visible: list, remaining: 0 };
  const visible = list.slice(0, limit);
  if (activeChannelId && !visible.some((c) => c.channel_id === activeChannelId)) {
    const active = list.find((c) => c.channel_id === activeChannelId);
    if (active) visible.push(active);
  }
  return { visible, remaining: Math.max(0, list.length - visible.length) };
}

export function buildSpanMediaSlides(span: MessageSpan): MediaPreviewSlide[] {
  const slides: MediaPreviewSlide[] = [];
  for (const msg of span.messages) {
    if (
      msg.msg_type === "image" ||
      msg.msg_type === "voice" ||
      msg.msg_type === "file" ||
      msg.degradation === "image_encrypted" ||
      msg.degradation === "voice_untranscribed"
    ) {
      slides.push({
        id: `${span.span_id}-${msg.message_id}`,
        title: msg.display_text.slice(0, 40) || "媒体附件",
        kindLabel: msg.msg_type === "image" || msg.degradation === "image_encrypted" ? "图片" : msg.msg_type === "voice" || msg.degradation === "voice_untranscribed" ? "语音" : "文件",
        subtitle: `${msg.sender_name} · ${span.session_title}`,
      });
    }
  }
  return slides;
}
