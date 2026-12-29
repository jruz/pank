import pank/sources
import pank/status

pub type Fact {
  Fact(name: String, value: sources.Fact)
}

pub type Snapshot {
  Snapshot(
    status: status.Status,
    height: Int,
    facts: List(Fact),
    published: List(Fact),
  )
}

pub type Span {
  Plain(String)
  Styled(target: String, text: String)
}
