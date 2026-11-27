import { pushAlert } from "../notifications/notifs";

let id: ReturnType<typeof setTimeout> | undefined;

export function armTimer(endAt: number, body: string) {
  clearTimeout(id);
  id = setTimeout(
    () => pushAlert({ app: "Timer", appId: "belovyn.timer", title: "Time's up", body }),
    Math.max(0, endAt - Date.now()),
  );
}

export const disarmTimer = () => clearTimeout(id);
