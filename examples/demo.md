# mdv demo

A **fast** markdown _viewer_ with ~~bloat~~ `inline code`, [links](https://example.com) and footnotes[^1].

> [!NOTE]
> GitHub-style alerts work.

> [!WARNING]
> So do warnings.

## Code

```rust
/// Doc comment
fn main() {
    let xs: Vec<u32> = (1..=10).filter(|x| x % 2 == 0).collect();
    println!("{xs:?} {}", "string");
}
```

```python
def fib(n: int) -> int:
    return n if n < 2 else fib(n - 1) + fib(n - 2)
```

## Mermaid

```mermaid
flowchart LR
    A[Open .md] --> B{Has diagrams?}
    B -- yes --> C[Load mermaid.js]
    B -- no --> D[Done, fast]
    C --> D
```

```mermaid
sequenceDiagram
    neovim->>disk: :w
    disk-->>mdv: inotify
    mdv->>webview: swap DOM
```

## Math

Inline $e^{i\pi} + 1 = 0$ and display:

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$

## Tables & tasks

| Feature | Status |
|---------|:------:|
| GFM     | ✅ |
| Mermaid | ✅ |
| Math    | ✅ |

- [x] render
- [ ] world domination

<details><summary>Raw HTML</summary>

Hidden content. <script>document.title = "XSS"</script>

</details>

[^1]: A footnote.
