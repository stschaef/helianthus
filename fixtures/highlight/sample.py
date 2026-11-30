import math
from dataclasses import dataclass

@dataclass
class Point:
    x: float
    y: float

    def norm(self) -> float:
        """Euclidean norm."""
        return math.hypot(self.x, self.y)  # comment

print(Point(3, 4).norm(), f"{1 + 2}")
