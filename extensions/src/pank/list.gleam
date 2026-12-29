pub fn reverse(items: List(a)) -> List(a) {
  reverse_onto(items, [])
}

pub fn reverse_onto(items: List(a), acc: List(a)) -> List(a) {
  case items {
    [] -> acc
    [head, ..tail] -> reverse_onto(tail, [head, ..acc])
  }
}

pub fn map(items: List(a), f: fn(a) -> b) -> List(b) {
  map_loop(items, f, [])
}

fn map_loop(items: List(a), f: fn(a) -> b, acc: List(b)) -> List(b) {
  case items {
    [] -> reverse(acc)
    [head, ..tail] -> map_loop(tail, f, [f(head), ..acc])
  }
}

pub fn append(left: List(a), right: List(a)) -> List(a) {
  let reversed = reverse(left)
  reverse_onto(reversed, right)
}

pub fn filter(items: List(a), f: fn(a) -> Bool) -> List(a) {
  case items {
    [] -> []
    [x, ..xs] ->
      case f(x) {
        True -> [x, ..filter(xs, f)]
        False -> filter(xs, f)
      }
  }
}

pub fn length(items: List(a)) -> Int {
  case items {
    [] -> 0
    [_, ..xs] -> 1 + length(xs)
  }
}

pub fn take(items: List(a), n: Int) -> List(a) {
  case items, n {
    [x, ..xs], n if n > 0 -> [x, ..take(xs, n - 1)]
    _, _ -> []
  }
}
