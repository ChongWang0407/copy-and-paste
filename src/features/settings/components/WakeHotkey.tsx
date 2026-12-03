import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { formatError } from "../../../shared/lib/errorMessage";
import type { Translate } from "../../../shared/types";
import { HotkeyField } from "./controls";

export function WakeHotkey({ value, t, saved }: { value: string; t: Translate; saved: (value: string) => void }) {
  const [feedback, setFeedback] = useState("");
  const [active, setActive] = useState(true);
  const [testing, setTesting] = useState(false);
  const timeout = useRef<number | undefined>(undefined);
  useEffect(() => {
    let alive = true;
    const check = () => void invoke<boolean>("main_hotkey_active").then((registered) => {
      if (alive) setActive(registered);
    }).catch(console.error);
    check();
    const listeners = [
      listen("clipboard-shown", check),
      listen("wake-hotkey-changed", check),
      listen("wake-hotkey-received", () => {
        if (!alive) return;
        window.clearTimeout(timeout.current);
        setTesting(false);
        setFeedback("hotkey_received");
      }),
    ];
    return () => {
      alive = false;
      window.clearTimeout(timeout.current);
      void invoke("test_main_hotkey", { enabled: false }).catch(console.error);
      for (const listener of listeners) void listener.then((off) => off());
    };
  }, [value]);
  const test = async () => {
    setFeedback("hotkey_press_now");
    setTesting(true);
    try {
      timeout.current = window.setTimeout(() => {
        setTesting(false);
        setFeedback("hotkey_not_received");
      }, 6000);
      await invoke("test_main_hotkey", { enabled: true });
    } catch {
      window.clearTimeout(timeout.current);
      setTesting(false);
      setFeedback("hotkey_occupied");
    }
  };
  const record = async (next: string) => {
    try {
      await invoke("register_hotkey", { hotkey: next });
      saved(next);
      setActive(true);
      setFeedback("");
    } catch (error) {
      const detail = formatError(error);
      setFeedback(detail.startsWith("hotkey_") ? detail : "hotkey_occupied");
      if (detail === "hotkey_restore_failed") setActive(false);
    }
  };
  return <div className="wake-hotkey-controls">
    <HotkeyField t={t} value={value} label={t("wake_hotkey")} onRecorded={record} />
    {value && <button type="button" className="link-button" disabled={testing} onClick={() => void test()}>{t("hotkey_try")}</button>}
    <span role="status">{!active ? t("hotkey_restore_failed") : feedback && t(feedback)}</span>
  </div>;
}
