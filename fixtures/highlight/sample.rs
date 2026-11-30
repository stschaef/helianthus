/// Doc comment.
#[derive(Debug, Clone)]
pub struct Point<T> { x: T, y: T }

impl Point<f64> {
    pub fn norm(&self) -> f64 {
        let s = "a <b> & c";
        (self.x * self.x + self.y * self.y).sqrt() // comment
    }
}

fn main() {
    let p = Point { x: 3.0, y: 4.0 };
    println!("{}", p.norm());
}
