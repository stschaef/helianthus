#import "@preview/example:0.1.0": thing
#set page(width: 10cm)

= Heading <intro>

Some *strong* and _emphasis_ text with `raw` and $x^2 + y_1$.

#let square(x) = x * x
- item #square(4)
+ numbered // comment

See @intro and https://typst.app.
