import { useCallback, useEffect, useState } from "react";

type AngleMode = "DEG" | "RAD";

type Key = {
  label: string;
  value: string;
  type?: "function" | "operator" | "action" | "equals";
};

const keys: Key[] = [
  { label: "sin", value: "sin(", type: "function" },
  { label: "cos", value: "cos(", type: "function" },
  { label: "tan", value: "tan(", type: "function" },
  { label: "√", value: "sqrt(", type: "function" },
  { label: "ln", value: "ln(", type: "function" },
  { label: "log", value: "log(", type: "function" },

  { label: "7", value: "7" },
  { label: "8", value: "8" },
  { label: "9", value: "9" },
  { label: "÷", value: "/", type: "operator" },
  { label: "(", value: "(" },
  { label: ")", value: ")" },

  { label: "4", value: "4" },
  { label: "5", value: "5" },
  { label: "6", value: "6" },
  { label: "×", value: "*", type: "operator" },
  { label: "π", value: "pi", type: "function" },
  { label: "e", value: "e", type: "function" },

  { label: "1", value: "1" },
  { label: "2", value: "2" },
  { label: "3", value: "3" },
  { label: "−", value: "-", type: "operator" },
  { label: "x²", value: "^2", type: "operator" },
  { label: "AC", value: "AC", type: "action" },

  { label: "0", value: "0" },
  { label: ".", value: "." },
  { label: "^", value: "^", type: "operator" },
  { label: "+", value: "+", type: "operator" },
  { label: "⌫", value: "DEL", type: "action" },
  { label: "=", value: "=", type: "equals" },
];

function evaluateExpression(input: string, mode: AngleMode): number {
  const tokens: string[] = [];
  let position = 0;

  while (position < input.length) {
    const remaining = input.slice(position);
    const match = remaining.match(
      /^\s*(?:(\d*\.?\d+(?:e[+-]?\d+)?)|([a-z]+)|([+\-*/^(),]))/i
    );

    if (!match) throw new Error("Invalid expression");

    tokens.push(match[1] ?? match[2]?.toLowerCase() ?? match[3]);
    position += match[0].length;
  }

  let cursor = 0;

  const peek = () => tokens[cursor];
  const consume = () => tokens[cursor++];

  const toRadians = (value: number) =>
    mode === "DEG" ? (value * Math.PI) / 180 : value;

  function primary(): number {
    const token = consume();

    if (!token) throw new Error("Incomplete expression");

    if (token === "(") {
      const value = expression();
      if (consume() !== ")") throw new Error("Missing closing bracket");
      return value;
    }

    if (/^\d/.test(token) || /^\.\d/.test(token)) {
      return Number(token);
    }

    if (token === "pi") return Math.PI;
    if (token === "e") return Math.E;

    if (/^[a-z]+$/.test(token)) {
      if (consume() !== "(") throw new Error("Expected opening bracket");

      const value = expression();

      if (consume() !== ")") throw new Error("Missing closing bracket");

      const functions: Record<string, (n: number) => number> = {
        sin: (n) => Math.sin(toRadians(n)),
        cos: (n) => Math.cos(toRadians(n)),
        tan: (n) => Math.tan(toRadians(n)),
        sqrt: Math.sqrt,
        abs: Math.abs,
        ln: Math.log,
        log: Math.log10,
      };

      const fn = functions[token];
      if (!fn) throw new Error("Unknown function");

      return fn(value);
    }

    throw new Error("Invalid expression");
  }

  function power(): number {
    const left = primary();

    if (peek() === "^") {
      consume();
      return left ** unary();
    }

    return left;
  }

  function unary(): number {
    if (peek() === "+") {
      consume();
      return unary();
    }

    if (peek() === "-") {
      consume();
      return -unary();
    }

    return power();
  }

  function term(): number {
    let value = unary();

    while (peek() === "*" || peek() === "/") {
      const operator = consume();
      const right = unary();

      value = operator === "*" ? value * right : value / right;
    }

    return value;
  }

  function expression(): number {
    let value = term();

    while (peek() === "+" || peek() === "-") {
      const operator = consume();
      const right = term();

      value = operator === "+" ? value + right : value - right;
    }

    return value;
  }

  const result = expression();

  if (cursor !== tokens.length || !Number.isFinite(result)) {
    throw new Error("Invalid result");
  }

  return result;
}

export default function CalculatorPage({
  onBack,
}: {
  onBack: () => void;
}) {
  const [expression, setExpression] = useState("");
  const [result, setResult] = useState("");
  const [mode, setMode] = useState<AngleMode>("DEG");
  const [error, setError] = useState(false);

  const calculate = useCallback(() => {
    if (!expression.trim()) return;

    try {
      const value = evaluateExpression(expression, mode);
      setResult(Number(value.toPrecision(12)).toString());
      setError(false);
    } catch {
      setResult("Error");
      setError(true);
    }
  }, [expression, mode]);

  const pressKey = useCallback(
    (value: string) => {
      if (value === "AC") {
        setExpression("");
        setResult("");
        setError(false);
        return;
      }

      if (value === "DEL") {
        setExpression((current) => current.slice(0, -1));
        setResult("");
        setError(false);
        return;
      }

      if (value === "=") {
        calculate();
        return;
      }

      setExpression((current) => current + value);
      setResult("");
      setError(false);
    },
    [calculate]
  );

  useEffect(() => {
    const handleKeyboard = (event: KeyboardEvent) => {
      const key = event.key;

      if (/^[0-9.]$/.test(key) || /^[+\-*/^()]$/.test(key)) {
        event.preventDefault();
        pressKey(key);
      } else if (key === "Enter" || key === "=") {
        event.preventDefault();
        pressKey("=");
      } else if (key === "Backspace") {
        event.preventDefault();
        pressKey("DEL");
      } else if (key === "Escape") {
        pressKey("AC");
      }
    };

    window.addEventListener("keydown", handleKeyboard);
    return () => window.removeEventListener("keydown", handleKeyboard);
  }, [pressKey]);

  return (
    <div className="calculator-page">
      <section className="calculator-display">
        <div className="calculator-top">
          <button className="calculator-back" onClick={onBack} title="Back to tools">
            ←
          </button>

          <div className="calculator-mode">
            {(["DEG", "RAD"] as const).map((angle) => (
              <button
                key={angle}
                className={mode === angle ? "active" : ""}
                onClick={() => setMode(angle)}
              >
                {angle}
              </button>
            ))}
          </div>
        </div>

        <div className="calculator-output">
          <div className="calculator-expression">
            {expression || "0"}
          </div>
          <div className={`calculator-result ${error ? "error" : ""}`}>
            {result || " "}
          </div>
        </div>

        <span className="calculator-hint">BEL0VYN · CALCULATOR</span>
      </section>

      <div className="calculator-keypad">
        {keys.map((key) => (
          <button
            key={`${key.label}-${key.value}`}
            className={`calculator-key ${key.type ?? ""}`}
            onClick={() => pressKey(key.value)}
          >
            {key.label}
          </button>
        ))}
      </div>
    </div>
  );
}
