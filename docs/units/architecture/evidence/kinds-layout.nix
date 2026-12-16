# The hand-made part of the figure of the kinds (the guide's "kinds" figure):
# where each kind sits and how some arrows bend. The kinds, their crates and
# every arrow come from [workspace.metadata.architecture]; default.nix fails
# when a kind has no position here, a position names no kind, a route names
# no drawn pair, or a pair of a kind with itself has no route.
{
  # TikZ coordinates of each kind's frame, x in units of 0.93 cm.
  positions = {
    root = "8,10.1";
    client = "1.6,8.6";
    client-library = "1.6,7";
    inbound = "1.6,4.6";
    store-adapter = "6.4,7";
    ports = "6.4,4.6";
    worker = "11,7";
    mapping = "11,4.6";
    facade = "14.6,7";
    domain = "14.6,4.6";
    contract = "6.4,2.2";
  };

  # Kinds drawn as a wide bar; an arrow to one drops straight onto its top.
  bars = {
    contract = "124mm";
  };

  # The one kind whose row is summarized as a single arrow and a sentence
  # instead of one arrow per allowed kind.
  summarized = "root";

  # TikZ paths for arrows that a straight line or a drop onto a bar would
  # draw through another frame, keyed "from->to".
  routes = {
    "client->contract" = "(client.west) -- ++(-.5,0) |- ([yshift=3pt]contract.west)";
    "client-library->contract" =
      "(client-library.west) -- ++(-.25,0) |- ([yshift=-1pt]contract.west)";
    "store-adapter->contract" =
      "([xshift=-14mm]store-adapter.south) -- ([xshift=-14mm]store-adapter.south |- contract.north)";
    "worker->contract" =
      "([xshift=12mm]worker.south) -- ([xshift=12mm]worker.south |- contract.north)";
    "mapping->contract" =
      "([xshift=-6mm]mapping.south) -- ([xshift=-6mm]mapping.south |- contract.north)";
    "domain->domain" = "(domain.south east) arc[start angle=0,end angle=-270,radius=2.5mm]";
    "inbound->store-adapter" = "(inbound.north) -- (store-adapter.west)";
    "worker->store-adapter" = "(worker.west) -- (store-adapter.east)";
  };

  # Where the label of an exception arrow sits, keyed "from->to". Empty while
  # the workspace has no exceptions.
  exceptionLabels = { };

  # Captions over the three columns of kinds.
  columns = [
    {
      x = "1.6";
      text = "request side";
    }
    {
      x = "6.4";
      text = "hub";
    }
    {
      x = "12.8";
      text = "device side";
    }
  ];
  columnsY = "11.1";
}
