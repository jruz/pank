pub type Field {
  Field(String, Json)
}

pub type Json {
  Null
  Str(String)
  Num(Int)
  Real(Float)
  Flag(Bool)
  Arr(List(Json))
  Obj(List(Field))
  Encoded(Json)
  Parsed(String)
}

pub fn get(value: Json, key: String) -> Json {
  case value {
    Obj(fields) -> lookup(fields, key)
    _ -> Null
  }
}

fn lookup(fields: List(Field), key: String) -> Json {
  case fields {
    [] -> Null
    [Field(name, value), ..rest] ->
      case name == key {
        True -> value
        False -> lookup(rest, key)
      }
  }
}

pub fn string(value: Json) -> String {
  case value {
    Str(s) -> s
    Num(n) -> decimal(n)
    _ -> ""
  }
}

pub fn decimal(n: Int) -> String {
  case n {
    0 -> "0"
    1 -> "1"
    2 -> "2"
    3 -> "3"
    4 -> "4"
    5 -> "5"
    6 -> "6"
    7 -> "7"
    8 -> "8"
    9 -> "9"
    _ if n < 0 -> "-" <> decimal(0 - n)
    _ -> decimal(n / 10) <> decimal(n % 10)
  }
}

pub fn items(value: Json) -> List(Json) {
  case value {
    Arr(xs) -> xs
    _ -> []
  }
}

pub fn join(xs: List(String), sep: String) -> String {
  case xs {
    [] -> ""
    [x] -> x
    [x, ..rest] -> x <> sep <> join(rest, sep)
  }
}

pub fn field(x: Json, key: String) {
  let value = get(x, key)
  string(value)
}

pub fn child(x: Json, key: String, nested: String) {
  let value = get(x, key)
  get(value, nested)
}

pub fn array(x: Json, key: String) {
  let value = get(x, key)
  items(value)
}
