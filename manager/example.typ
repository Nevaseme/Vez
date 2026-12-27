#set page(width: 15cm, margin: 16mm)
#set text(size: 13pt)

= The simple pendulum

For a small swing, the period $T$ depends
on the length $L$ and local gravity $g$.

$ T = 2 pi sqrt(L / g) $

== Changing the length

Doubling the length increases the period
by a factor of $sqrt(2)$. At sea level,
$g approx 9.81 thin "m/s"^2$.

#table(
  columns: (1fr, 1fr), align: center,
  inset: 7pt, stroke: 0.5pt + silver,
  table.header([*Length*], [*Period*]),
  [0.25 m], [1.00 s],
  [0.50 m], [1.42 s],
  [1.00 m], [2.01 s],
)
