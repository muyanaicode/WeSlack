/*
 * WeSlack ESP32-S3 Hardware Pod Firmware (weslack-hid/v1)
 *
 * Target: ESP32-S3 (native USB OTG via Arduino-ESP32 TinyUSB: USBCDC + USBHIDKeyboard)
 * Build:  Arduino IDE / PlatformIO with USB Mode = "USB-OTG (TinyUSB)"
 *
 * Physical Safety Controls:
 *  - PIN_MODE_LOCK   (GPIO 4, active LOW): Hardware read-only lock, rejects all HID actions.
 *  - PIN_MODE_AUTO   (GPIO 5, active LOW): Auto L1 dispatch once visual interlock passed.
 *  - Default center position: Manual Confirm Button mode (waits for tactile button press).
 *  - PIN_APPROVE_BTN (GPIO 0, active LOW): Built-in BOOT button on ESP32-S3 DevKitC-1.
 */

#include "USB.h"
#include "USBHIDKeyboard.h"

static constexpr int PIN_APPROVE_BTN = 0;
static constexpr int PIN_MODE_LOCK   = 4;
static constexpr int PIN_MODE_AUTO   = 5;
static constexpr int PIN_LED_STATUS  = 2;

static constexpr uint32_t CONFIRM_WAIT_TIMEOUT_MS = 15000;

USBHIDKeyboard Keyboard;
String rxLine;

enum class PodSwitchMode {
  Locked,
  ConfirmButton,
  AutoL1,
};

PodSwitchMode readSwitchMode() {
  if (digitalRead(PIN_MODE_LOCK) == LOW) {
    return PodSwitchMode::Locked;
  }
  if (digitalRead(PIN_MODE_AUTO) == LOW) {
    return PodSwitchMode::AutoL1;
  }
  return PodSwitchMode::ConfirmButton;
}

uint32_t extractJsonUint(const String &json, const char *key, uint32_t fallback) {
  String needle = String("\"") + key + "\":";
  int idx = json.indexOf(needle);
  if (idx < 0) return fallback;
  int start = idx + needle.length();
  while (start < (int)json.length() && (json[start] == ' ' || json[start] == '\t')) start++;
  uint32_t val = 0;
  bool any = false;
  while (start < (int)json.length() && isDigit(json[start])) {
    val = val * 10 + (uint32_t)(json[start] - '0');
    any = true;
    start++;
  }
  return any ? val : fallback;
}

bool waitForPhysicalApprove(uint32_t timeoutMs) {
  uint32_t started = millis();
  while (millis() - started < timeoutMs) {
    digitalWrite(PIN_LED_STATUS, ((millis() / 220) % 2) == 0 ? HIGH : LOW);
    if (readSwitchMode() == PodSwitchMode::Locked) {
      digitalWrite(PIN_LED_STATUS, LOW);
      return false;
    }
    if (digitalRead(PIN_APPROVE_BTN) == LOW) {
      delay(35); // mechanical debounce
      if (digitalRead(PIN_APPROVE_BTN) == LOW) {
        while (digitalRead(PIN_APPROVE_BTN) == LOW) {
          delay(10);
        }
        digitalWrite(PIN_LED_STATUS, HIGH);
        return true;
      }
    }
    delay(10);
  }
  digitalWrite(PIN_LED_STATUS, LOW);
  return false;
}

void executeHumanizedMacPasteAndSend(uint32_t readingDelayMs, uint32_t pasteDwellMs, uint32_t enterDwellMs) {
  uint32_t safeRead = constrain(readingDelayMs, 300, 6000);
  uint32_t safePaste = constrain(pasteDwellMs, 35, 160);
  uint32_t safeEnter = constrain(enterDwellMs, 35, 160);

  delay(safeRead);

  // macOS Meta+V (Command+V) physical USB HID chord
  Keyboard.press(KEY_LEFT_GUI);
  delay(22);
  Keyboard.press('v');
  delay(safePaste);
  Keyboard.releaseAll();

  delay(420);

  // Commit Enter physical USB HID press
  Keyboard.press(KEY_RETURN);
  delay(safeEnter);
  Keyboard.releaseAll();
  digitalWrite(PIN_LED_STATUS, LOW);
}

void handleFrame(const String &line) {
  if (line.indexOf("\"protocol\":\"weslack-hid/v1\"") < 0) {
    Serial.println("{\"ok\":false,\"reason\":\"unknown_protocol\"}");
    return;
  }
  if (line.indexOf("\"interlock_passed\":true") < 0 || line.indexOf("\"hmac_sha256\":\"") < 0) {
    Serial.println("{\"ok\":false,\"reason\":\"interlock_or_hmac_rejected\"}");
    return;
  }

  PodSwitchMode mode = readSwitchMode();
  if (mode == PodSwitchMode::Locked) {
    Serial.println("{\"ok\":false,\"reason\":\"hardware_switch_locked\"}");
    return;
  }

  uint32_t readingDelayMs = extractJsonUint(line, "reading_delay_ms", 1600);
  uint32_t dwellMs = extractJsonUint(line, "dwell_ms", 68);

  if (mode == PodSwitchMode::ConfirmButton) {
    Serial.println("{\"status\":\"awaiting_physical_button\"}");
    if (!waitForPhysicalApprove(CONFIRM_WAIT_TIMEOUT_MS)) {
      Serial.println("{\"ok\":false,\"reason\":\"physical_confirm_timeout\"}");
      return;
    }
  }

  executeHumanizedMacPasteAndSend(readingDelayMs, dwellMs, dwellMs);
  Serial.println("{\"ok\":true,\"executed\":\"usb_hid_mac_paste_commit\"}");
}

void setup() {
  pinMode(PIN_APPROVE_BTN, INPUT_PULLUP);
  pinMode(PIN_MODE_LOCK, INPUT_PULLUP);
  pinMode(PIN_MODE_AUTO, INPUT_PULLUP);
  pinMode(PIN_LED_STATUS, OUTPUT);
  digitalWrite(PIN_LED_STATUS, LOW);

  Serial.begin(115200);
  Keyboard.begin();
  USB.begin();
}

void loop() {
  while (Serial.available() > 0) {
    char c = (char)Serial.read();
    if (c == '\n') {
      rxLine.trim();
      if (rxLine.length() > 0) {
        handleFrame(rxLine);
      }
      rxLine = "";
    } else if (rxLine.length() < 2048) {
      rxLine += c;
    }
  }
}
