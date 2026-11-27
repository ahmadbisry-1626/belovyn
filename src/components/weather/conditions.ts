import {
  Cloud,
  CloudDrizzle,
  CloudFog,
  CloudLightning,
  CloudMoon,
  CloudRain,
  CloudSnow,
  CloudSun,
  Moon,
  Sun,
  type LucideIcon,
} from "lucide-react";

type Condition = { label: string; Icon: LucideIcon; color: string };

const AMBER = "#f5b85c";
const SKY = "#8bdfff";
const BLUE = "#60a5fa";
const VIOLET = "#a78bfa";
const GRAY = "#a1a1aa";
const ICE = "#bae6fd";

// WMO weather codes used by Open-Meteo
export function conditionOf(code: number, isDay: boolean): Condition {
  if (code === 0)
    return isDay
      ? { label: "Clear sky", Icon: Sun, color: AMBER }
      : { label: "Clear night", Icon: Moon, color: VIOLET };
  if (code <= 2)
    return {
      label: code === 1 ? "Mostly clear" : "Partly cloudy",
      Icon: isDay ? CloudSun : CloudMoon,
      color: isDay ? AMBER : VIOLET,
    };
  if (code === 3) return { label: "Overcast", Icon: Cloud, color: GRAY };
  if (code <= 48) return { label: "Foggy", Icon: CloudFog, color: GRAY };
  if (code <= 57) return { label: "Drizzle", Icon: CloudDrizzle, color: SKY };
  if (code <= 67) return { label: "Rain", Icon: CloudRain, color: BLUE };
  if (code <= 77) return { label: "Snow", Icon: CloudSnow, color: ICE };
  if (code <= 82) return { label: "Rain showers", Icon: CloudRain, color: BLUE };
  if (code <= 86) return { label: "Snow showers", Icon: CloudSnow, color: ICE };
  return { label: "Thunderstorm", Icon: CloudLightning, color: VIOLET };
}
