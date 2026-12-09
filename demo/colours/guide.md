# Colours in Markdown

Running text with *emphasis*, **strong words**, `code` and a
[link](https://example.org/page), or a bare one: https://example.org.

## Lists and quotes

- a plain item
- [x] a task that is done
1. a numbered item, with `inline code`

> Quoted text, with **strong words** in it.

<!-- A comment in HTML can run
     over lines too. -->

## Code

A block that names its language is coloured as that language:

```rust
/* a comment that is not closed inside the block
fn hidden() {}
```

The fence ends the block, *and the comment with it*.

```python
def f(x): return """a string
that runs over lines"""
```

~~~
A block that names none is plain code: *no* emphasis, # no heading.
~~~

---

After the blocks, *text* again.
