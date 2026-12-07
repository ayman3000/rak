The Typst engine is ready (version {VERSION}). A document is a .typ text file: Typst markup, compiled to PDF in well under a second.

Where things go
- The engine is shared: never install Typst, LaTeX or pandoc in the project.
- The document goes in this project's folder, in a folder of its own named for it (report/, cv/, invoice/) unless the person named a place:
  report/main.typ    the document
  report/*.png       pictures it uses (copy pictures from elsewhere here first)
  report/fonts/      font files, only if the person gave some
  report/main.pdf    what is compiled
- Data from a file (CSV, JSON) can be read by the document itself: csv("data.csv"), json("data.json").

Commands (run_shell, from the project folder)
  "{ENGINE}" compile report/main.typ
  "{ENGINE}" compile report/main.typ "report/check-{p}.png" --ppi 80 --pages 1,2
  "{ENGINE}" fonts
compile writes report/main.pdf beside the file; with fonts/ add --font-path report/fonts. Errors name the line and say what is wrong: fix and compile again.

How to work
1. Take the person's words: what the document is, the paper (A4 unless they are in the US or Canada: "us-letter"), the language, what goes in it. Never invent details they did not give (e-mails, addresses, phone numbers, invoice numbers, dates other than today): put a clear [placeholder] in the document and list those in your reply.
2. Write main.typ, compile it, then look at a page or two as PNG (view_image): overflowing tables, a lonely heading at a page's foot, wrong fonts and right-to-left mistakes show there. Delete the check PNGs after.
3. Give the PDF's path and its page count. Leave the .typ there: the person can ask for changes and you compile again.

Typst, briefly
- In text, # $ * _ @ < ` \ are markup: write \# \$ \* \_ \@ \< for the character itself (prices: \$400; e-mails: name\@example.com; "No. 12", not "#12").
- Markup: = Heading, == Sub-heading, *bold*, _italic_, - bullet, + numbered, `code`, $x^2$ math, <label> and @label, #footnote[...], #link("https://…")[text].
- Code starts with #: #set page(paper: "a4", margin: 2cm, numbering: "1"), #set text(font: "Helvetica", size: 11pt), #set par(justify: true), #set heading(numbering: "1.").
- Header and footer: #set page(header: [...], footer: context [#counter(page).display("1 / 1", both: true)]).
- #show heading: set text(fill: rgb("#1f4e79")) styles every heading; #show "rak": strong styles a word everywhere.
- Layout: #align(center)[...], #grid(columns: (1fr, 2fr), gutter: 12pt, [left], [right]), #v(1em), #h(1fr), #pagebreak(), #box(...), #block(fill: luma(240), inset: 10pt, radius: 4pt)[...], #line(length: 100%).
- Tables: #table(columns: (auto, 1fr, auto), align: (left, left, right), table.header([*Item*], [*Note*], [*Price*]), [Pen], [Blue], [2.00]). For many rows from data: ..rows.flatten().
- Pictures: #image("logo.png", width: 30%); #figure(image("chart.png"), caption: [...]). Contents: #outline().
- Variables and loops: #let total = 12.5, #for item in items [...], #if x > 3 [...] else [...]; numbers shown with #str(n) or #calc.round(x, digits: 2).
- Colours: rgb("#hex"), luma(0-255), and named ones (blue, gray, red …).
- Fonts: system fonts by name (run "fonts" to see them); Typst also has Libertinus Serif, New Computer Modern and DejaVu Sans Mono built in. A font missing a letter falls back, so give a list: font: ("Helvetica", "Arial").
- Arabic, Hebrew, Persian: #set text(lang: "ar", font: ("Geeza Pro", "Arial", "Noto Naskh Arabic")) makes the text right-to-left; text in two languages needs no more than that. Check a page as PNG.
- #import "@preview/NAME:VERSION" packages download from the internet on first use: use one only when the built-ins cannot do it.

Licence: Typst is Apache-2.0, free for everyone, companies included.
